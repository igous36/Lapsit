//! 适配新版 SAI2 用的探测工具：找画布链表在 exe 里的偏移和画布结构里各字段的偏移。
//!
//! 用法：在 SAI2 里新建一张尺寸特别的画布（比如 1234×567），然后
//! `cargo run --release -p lapsit-recorder --example sai_probe -- 1234 567`
//!
//! 输出 exe 的 MD5、基址；在 exe 映像里找 `*(基址+偏移) = 哨兵`、`*(哨兵) = 画布`、画布里某处是这对宽高的偏移；
//! 再在画布结构里找各级缓存（`**(画布+k)` 的 +0x10/+0x14 是宽高）和 UTF-16 名字。

#[cfg(not(windows))]
fn main() {
    eprintln!("只支持 Windows");
}

#[cfg(windows)]
fn main() {
    win::main();
}

#[cfg(windows)]
mod win {
    use md5::{Digest, Md5};
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{HANDLE, HMODULE};
    use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{EnumProcessModulesEx, LIST_MODULES_DEFAULT};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };

    fn read(h: HANDLE, addr: u64, buf: &mut [u8]) -> bool {
        if !(0x10000..=0x7fff_ffff_ffff).contains(&addr) {
            return false;
        }
        let mut got = 0usize;
        unsafe { ReadProcessMemory(h, addr as usize as *const _, buf.as_mut_ptr().cast(), buf.len(), Some(&mut got)) }.is_ok()
            && got == buf.len()
    }
    fn u64_at(h: HANDLE, a: u64) -> Option<u64> {
        let mut b = [0u8; 8];
        read(h, a, &mut b).then(|| u64::from_le_bytes(b))
    }
    fn i32_at(b: &[u8], o: usize) -> i32 {
        i32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }

    fn find_pid(name: &str) -> Option<u32> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]);
                if n.eq_ignore_ascii_case(name) {
                    return Some(e.th32ProcessID);
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            None
        }
    }

    pub fn main() {
        let args: Vec<i32> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
        let (w, hgt) = (args.first().copied().unwrap_or(1234), args.get(1).copied().unwrap_or(567));
        let Some(pid) = find_pid("sai2.exe") else {
            println!("没有找到 sai2.exe");
            return;
        };
        let h = unsafe { OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, false, pid) }.expect("打开进程");
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.expect("exe 路径");
        let exe = String::from_utf16_lossy(&buf[..len as usize]);
        let md5: String = Md5::digest(std::fs::read(&exe).expect("读 exe")).iter().map(|b| format!("{b:02x}")).collect();
        let mut m = [HMODULE::default(); 1];
        let mut need = 0u32;
        unsafe { EnumProcessModulesEx(h, m.as_mut_ptr(), 8, &mut need, LIST_MODULES_DEFAULT) }.expect("模块");
        let base = m[0].0 as usize as u64;
        let mut hdr = vec![0u8; 0x400];
        read(h, base, &mut hdr);
        let pe = u32::from_le_bytes(hdr[0x3c..0x40].try_into().unwrap()) as usize;
        let image = u32::from_le_bytes(hdr[pe + 0x18 + 56..pe + 0x18 + 60].try_into().unwrap()) as u64;
        println!("exe {exe}\nMD5 {md5}\n基址 0x{base:x}，映像 0x{image:x} 字节，找 {w}×{hgt}");

        let mut found = 0;
        let mut chunk = vec![0u8; 0x10000];
        let mut canvas = vec![0u8; 0x1000];
        let mut off = 0u64;
        while off < image {
            let n = chunk.len().min((image - off) as usize);
            if !read(h, base + off, &mut chunk[..n]) {
                off += 0x1000;
                continue;
            }
            for i in (0..n).step_by(8) {
                let sentinel = u64::from_le_bytes(chunk[i..i + 8].try_into().unwrap());
                if sentinel < 0x10000 || (sentinel >= base && sentinel < base + image) {
                    continue;
                }
                let Some(first) = u64_at(h, sentinel) else { continue };
                // 链表里前几张画布都看一下
                let mut c = first;
                for depth in 0..8 {
                    if !read(h, c, &mut canvas) {
                        break;
                    }
                    for k in (0..0x400).step_by(4) {
                        if i32_at(&canvas, k) == w && i32_at(&canvas, k + 4) == hgt {
                            println!("候选：session_offset 0x{:x}，链表第 {} 张，宽高在 +0x{k:x}（画布 0x{c:x}）", off + i as u64, depth + 1);
                            report_canvas(h, c, &canvas, w, hgt);
                            found += 1;
                        }
                    }
                    match u64_at(h, c) {
                        Some(n) if n != 0 && n != c => c = n,
                        _ => break,
                    }
                }
                if found > 20 {
                    return;
                }
            }
            off += n as u64;
        }
        if found == 0 {
            println!("没找到。确认 SAI2 里开着 {w}×{hgt} 的画布");
        }
    }

    fn report_canvas(h: HANDLE, c: u64, canvas: &[u8], w: i32, hgt: i32) {
        // 各级缓存：**(画布+k) 的 +0x10/+0x14 是宽高，+0x18/+0x1c 是块数
        for k in (0..0x400).step_by(8) {
            let p = u64::from_le_bytes(canvas[k..k + 8].try_into().unwrap());
            let Some(map) = u64_at(h, p) else { continue };
            let mut b = [0u8; 0x20];
            if !read(h, map, &mut b) {
                continue;
            }
            if i32_at(&b, 0x10) == w && i32_at(&b, 0x14) == hgt {
                let mut levels = Vec::new();
                for l in 0..11 {
                    let lp = u64::from_le_bytes(canvas[k + 8 * l..k + 8 * l + 8].try_into().unwrap());
                    let mut lb = [0u8; 0x20];
                    if u64_at(h, lp).is_some_and(|m| read(h, m, &mut lb)) {
                        levels.push(format!("{}×{}", i32_at(&lb, 0x10), i32_at(&lb, 0x14)));
                    }
                }
                println!("  缓存表在 +0x{k:x}：{}（块数 {}×{}）", levels.join(" "), i32_at(&b, 0x18), i32_at(&b, 0x1c));
            }
        }
        // UTF-16 字符串：连续 4 个以上可打印字符
        let mut big = vec![0u8; 0x1000];
        if read(h, c, &mut big) {
            let mut k = 0;
            while k + 8 < big.len() {
                let units: Vec<u16> = big[k..].as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b)).take_while(|&u| u != 0).take(260).collect();
                if units.len() >= 4 && units.iter().all(|&u| u >= 0x20 && !(0xd800..0xe000).contains(&u)) {
                    println!("  字符串 +0x{k:x}：{}", String::from_utf16_lossy(&units));
                    k += (units.len() * 2 + 2).next_multiple_of(4);
                } else {
                    k += 4;
                }
            }
        }
    }
}

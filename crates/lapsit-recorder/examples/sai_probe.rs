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
            println!("按旧链表结构没找到，改为全内存搜索");
            deep(h, base, image, w, hgt);
        }
    }

    /// 扫进程所有已提交的可读内存，找连续的两个 i32 = 宽、高；再找 exe 映像里哪些全局变量（一层或两层指针）指到这些结构附近。
    fn deep(h: HANDLE, base: u64, image: u64, w: i32, hgt: i32) {
        use windows::Win32::System::Memory::{VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS};
        let mut hits: Vec<u64> = Vec::new();
        let mut addr = 0u64;
        let mut scanned = 0u64;
        while addr < 0x7fff_ffff_0000 {
            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            let n = unsafe { VirtualQueryEx(h, Some(addr as usize as *const _), &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
            if n == 0 {
                break;
            }
            let start = mbi.BaseAddress as usize as u64;
            let size = mbi.RegionSize as u64;
            let readable = mbi.State == MEM_COMMIT && (mbi.Protect.0 & (PAGE_NOACCESS.0 | PAGE_GUARD.0)) == 0 && mbi.Protect.0 != 0;
            if readable && size <= 1 << 31 {
                let mut off = 0u64;
                let mut buf = vec![0u8; 1 << 20];
                while off < size {
                    let n = (buf.len() as u64).min(size - off) as usize;
                    if read(h, start + off, &mut buf[..n]) {
                        scanned += n as u64;
                        for i in (0..n.saturating_sub(8)).step_by(4) {
                            if i32_at(&buf, i) == w && i32_at(&buf, i + 4) == hgt {
                                hits.push(start + off + i as u64);
                            }
                        }
                    }
                    off += n as u64;
                }
            }
            addr = start + size;
        }
        println!("扫了 {} MB，宽高 {w}×{hgt} 出现 {} 处", scanned >> 20, hits.len());
        for &x in hits.iter().take(40) {
            let tag = if x >= base && x < base + image { format!("（exe 内 +0x{:x}）", x - base) } else { String::new() };
            println!("  0x{x:x}{tag}");
        }
        hits.truncate(2000);
        hits.sort();
        // 某个值 v 指到某个命中点前 0x1000 字节以内：v 可能是那个结构的起点
        let near = |v: u64| -> Option<u64> {
            let i = hits.partition_point(|&x| x < v);
            hits.get(i).filter(|&&x| x - v < 0x1000).map(|&x| x - v)
        };
        let mut chunk = vec![0u8; 0x10000];
        let mut off = 0u64;
        let mut shown = 0;
        while off < image && shown < 60 {
            let n = chunk.len().min((image - off) as usize);
            if read(h, base + off, &mut chunk[..n]) {
                for i in (0..n).step_by(8) {
                    let v = u64::from_le_bytes(chunk[i..i + 8].try_into().unwrap());
                    if !(0x10000..=0x7fff_ffff_ffff).contains(&v) {
                        continue;
                    }
                    let g = off + i as u64;
                    if let Some(k) = near(v) {
                        println!("全局 +0x{g:x} → 0x{v:x}，宽高在 +0x{k:x}");
                        shown += 1;
                    }
                    if let Some(v2) = u64_at(h, v) {
                        if let Some(k) = near(v2) {
                            println!("全局 +0x{g:x} → 0x{v:x} → 0x{v2:x}，宽高在 +0x{k:x}");
                            shown += 1;
                            if shown <= 6 {
                                let mut c = vec![0u8; 0x1000];
                                if read(h, v2, &mut c) {
                                    report_canvas(h, v2, &c, w, hgt);
                                }
                            }
                        }
                    }
                }
            }
            off += n as u64;
        }
        if shown == 0 {
            println!("exe 里没有全局变量指到这些位置（一两层指针内）");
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

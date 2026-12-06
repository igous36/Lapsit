//! 从绘画软件的窗口标题认出当前是哪张画。
//!
//! 同一张画跨多天、多次打开，要接到同一个作品下面，所以先找标题里像文件名的部分
//! （带 .psd、.kra、.clip 这类扩展名），找不到再按各软件的标题格式猜。
//! 认不出来（比如 PS 的主页，没有打开文档）返回 `None`，这时不录。
//!
//! 没保存过的文档（名字里没有扩展名，比如 PS 的“未标题-1”）`saved` 是 false：
//! 软件每次启动都重新编号，不同的画会撞名，调用方要再加上窗口之类的区分。

/// 认出来的作品：`key` 用来比较是不是同一张，`name` 给人看。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtworkGuess {
    pub key: String,
    pub name: String,
    /// 名字是文件名（带扩展名），跨天、重开软件都能认回同一张。
    pub saved: bool,
}

const ART_EXTENSIONS: &[&str] = &[
    "psd", "psb", "kra", "clip", "sai", "sai2", "ora", "xcf", "mdp", "procreate", "png", "jpg", "jpeg", "tif",
    "tiff", "webp", "bmp", "cmc", "lip",
];

/// 已知软件名，标题里只有这些词时说明没打开文档。
const APP_NAMES: &[&str] = &[
    "adobe photoshop",
    "photoshop",
    "krita",
    "clip studio paint",
    "painttool sai",
    "sai",
    "medibang paint",
    "firealpaca",
    "aseprite",
];

fn has_art_extension(token: &str) -> bool {
    match token.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => {
            let ext = ext.to_ascii_lowercase();
            ART_EXTENSIONS.contains(&ext.as_str())
        }
        _ => false,
    }
}

/// 像不像文件名：有主名，扩展名是 1–5 个字母数字（PS 还能存 gif、pdf 等列表外的格式）。
pub fn looks_like_file(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((stem, ext)) => {
            !stem.trim().is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
        }
        None => false,
    }
}

/// 软件名后面可以跟的版本号一类的词，比如 "Adobe Photoshop 2025"、"PaintTool SAI Ver.2 (64bit)"。
fn is_version_word(token: &str) -> bool {
    let alnum: String = token.chars().filter(|c| c.is_alphanumeric()).collect();
    alnum.is_empty()
        || alnum.chars().all(|c| c.is_ascii_digit())
        || ["ver", "cc", "x64", "64bit", "32bit", "pro", "ex", "debut", "beta"].iter().any(|w| alnum == *w)
        || alnum.starts_with("ver")
        || alnum.starts_with("preview")
        || alnum.starts_with("alpha")
}

/// 整个字符串只是软件名（可带版本号），说明没有打开文档。
fn is_app_name(s: &str) -> bool {
    let lower = s.trim().to_lowercase();
    APP_NAMES.iter().any(|n| match lower.strip_prefix(n) {
        Some(rest) => {
            (rest.is_empty() || rest.starts_with([' ', '(', '-']))
                && rest.split_whitespace().all(is_version_word)
        }
        None => false,
    })
}

/// 去掉标题里表示“未保存”的星号。
fn strip_dirty_marks(s: &str) -> &str {
    let s = s.trim();
    // SAI2 在没保存的改动后面加 " (*)"
    let s = s.strip_suffix("(*)").unwrap_or(s).trim_end();
    s.trim_start_matches('*').trim_end_matches('*').trim()
}

pub fn guess_from_title(process: &str, title: &str) -> Option<ArtworkGuess> {
    let title = strip_dirty_marks(title);
    if title.is_empty() {
        return None;
    }
    // Krita 的画布都在主窗口里，标题是“名字 - Krita”。别的窗口（新建图像、导出这类对话框）不是画布
    if process.to_ascii_lowercase().starts_with("krita") && !is_krita_main_title(title) {
        return None;
    }

    // 1. 标题里有像文件名的片段（文件名本身可能带空格，所以从扩展名往前找到分隔符）
    let separators = ['[', ']', '(', ')', '<', '>', '|', '"', '\t'];
    for part in title.split(|c| separators.contains(&c)).flat_map(|p| p.split(" - ")).flat_map(|p| p.split(" @ ")) {
        let part = strip_dirty_marks(part);
        let name = part.rsplit(['/', '\\']).next().unwrap_or(part).trim();
        if has_art_extension(name) {
            return Some(make(name, true));
        }
    }

    // 2. 按软件的标题格式
    let proc = process.to_ascii_lowercase();
    let candidate = if proc.starts_with("photoshop") {
        // "未标题-1 @ 66.7% (图层 1, RGB/8#) *"。没有 " @ " 的不是文档窗口（主页、启动时的对话框之类）
        title.split_once(" @ ")?.0
    } else {
        // "名字 - 软件名"，或者 SAI2 的 "软件名 - 名字"
        match title.rsplit_once(" - ") {
            Some((left, right)) if is_app_name(right) => left,
            _ => match title.split_once(" - ") {
                Some((left, right)) if is_app_name(left) => right,
                _ => title,
            },
        }
    };
    let candidate = strip_dirty_marks(candidate);
    // Krita 在名字后面带着图像占用的内存，比如 “[未保存] (3.5 MiB)”，画着画着会变，不算名字
    let candidate = if proc.starts_with("krita") { strip_dirty_marks(strip_size_suffix(candidate)) } else { candidate };
    if candidate.is_empty() || is_app_name(candidate) {
        return None;
    }
    Some(make(candidate, looks_like_file(candidate)))
}

/// Krita 主窗口的标题：以 “ - Krita” 结尾（大小写不限）。
fn is_krita_main_title(title: &str) -> bool {
    title.rsplit_once(" - ").is_some_and(|(_, app)| app.trim().eq_ignore_ascii_case("krita"))
}

/// 去掉结尾的 “(3.5 MiB)” 这类大小。
fn strip_size_suffix(s: &str) -> &str {
    let t = s.trim_end();
    if let Some(inner) = t.strip_suffix(')') {
        if let Some((head, size)) = inner.rsplit_once('(') {
            let size = size.trim();
            let is_size = size.ends_with('B') && size.chars().next().is_some_and(|c| c.is_ascii_digit());
            if is_size {
                return head.trim_end();
            }
        }
    }
    t
}

fn make(name: &str, saved: bool) -> ArtworkGuess {
    ArtworkGuess { key: name.to_lowercase(), name: name.to_string(), saved }
}

/// PS 窗口标题里的文档名：` @ ` 前面那一段，和插件里的 `document.title` 一样。
///
/// [`guess_from_title`] 会把 ` - `、括号等当分隔符（别的软件的标题需要），
/// 文件名本身带这些符号时（`角色 - 草稿.psd`、`[wip] cat.psd`）认出来的名字会短一截，和插件对不上。
pub fn ps_document_name(title: &str) -> String {
    let s = strip_dirty_marks(title);
    let s = s.split_once(" @ ").map_or(s, |(name, _)| name);
    strip_dirty_marks(s).to_string()
}

/// 两个名字是不是同一张画：忽略大小写、未保存的星号，PS 标题里 ` @ ` 后面是缩放和图层信息，不算名字。
///
/// 窗口标题是 `sea.psd @ 33% (RGB/8)`，插件里 `document.title` 只有 `sea.psd`，两边都用它比较。
pub fn same_document(a: &str, b: &str) -> bool {
    fn name(s: &str) -> String {
        let s = strip_dirty_marks(s);
        let s = s.split_once(" @ ").map_or(s, |(name, _)| name);
        strip_dirty_marks(s).to_lowercase()
    }
    let (a, b) = (name(a), name(b));
    !a.is_empty() && a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(p: &str, t: &str) -> Option<String> {
        guess_from_title(p, t).map(|g| g.name)
    }

    #[test]
    fn photoshop_titles() {
        assert_eq!(key("Photoshop.exe", "commission_03.psd @ 33.3% (Layer 1, RGB/8#) *").as_deref(), Some("commission_03.psd"));
        assert_eq!(key("Photoshop.exe", "未标题-1 @ 66.7% (图层 1, RGB/8#) *").as_deref(), Some("未标题-1"));
        assert_eq!(key("Photoshop.exe", "Adobe Photoshop 2025"), None);
        // PS 启动时弹的对话框
        assert_eq!(key("Photoshop.exe", "ccx_fnft_dialog_name"), None);
    }

    #[test]
    fn file_name_with_spaces_and_path() {
        assert_eq!(key("krita.exe", "[*]my cat.kra - Krita").as_deref(), Some("my cat.kra"));
        assert_eq!(key("sai2.exe", r"PaintTool SAI Ver.2 - [D:\art\sky.sai2]").as_deref(), Some("sky.sai2"));
        assert_eq!(key("sai2.exe", "PaintTool SAI Ver.2 (64bit) Alpha.2026.12.01 - 新建画布2").as_deref(), Some("新建画布2"));
        assert_eq!(key("sai2.exe", "PaintTool SAI Ver.2 (64bit) Alpha.2026.12.01"), None);
        // 画了一笔以后标题多了 (*)，还是同一张
        assert_eq!(key("sai2.exe", "PaintTool SAI Ver.2 (64bit) Alpha.2026.12.01 - 新建画布2 (*)").as_deref(), Some("新建画布2"));
        assert_eq!(key("sai2.exe", r"PaintTool SAI Ver.2 (64bit) - [D:\art\sky.sai2] (*)").as_deref(), Some("sky.sai2"));
        assert!(same_document("新建画布2 (*)", "新建画布2"));
    }

    #[test]
    fn generic_suffix() {
        assert_eq!(key("CLIPStudioPaint.exe", "Page 1 - CLIP STUDIO PAINT").as_deref(), Some("Page 1"));
        assert_eq!(key("krita.exe", "Krita"), None);
        assert_eq!(key("x.exe", "   "), None);
    }

    #[test]
    fn same_artwork_same_key() {
        let a = guess_from_title("Photoshop.exe", "Sky.psd @ 50% (RGB/8)").unwrap();
        let b = guess_from_title("Photoshop.exe", "sky.PSD @ 25% (Layer 3, RGB/8) *").unwrap();
        assert_eq!(a.key, b.key);
    }

    #[test]
    fn krita_titles_with_memory_size() {
        assert_eq!(key("krita.exe", "cat.kra (3.5 MiB) * - Krita").as_deref(), Some("cat.kra"));
        assert_eq!(key("krita.exe", "cat.kra (12.1 MiB)  - Krita").as_deref(), Some("cat.kra"));
        // 没保存的画：名字跟着界面语言，大小变了还是同一个名字
        let a = guess_from_title("krita.exe", " [未保存]  (1.2 MiB) * - Krita").unwrap();
        let b = guess_from_title("krita.exe", " [未保存]  (8.0 MiB) - Krita").unwrap();
        assert_eq!(a.key, b.key);
        assert_eq!(a.name, "[未保存]");
        assert!(!a.saved);
        assert_eq!(key("krita.exe", " [Not Saved]  (640 KiB) * - Krita").as_deref(), Some("[Not Saved]"));
        // Krita 5.3 的写法
        assert_eq!(key("krita.exe", "[未保存图像] (66.6 MiB) * - Krita").as_deref(), Some("[未保存图像]"));
        // 新建图像、导出等对话框不是画布
        assert_eq!(key("krita.exe", "新建图像"), None);
        assert_eq!(key("krita.exe", "Create New Document"), None);
        assert_eq!(key("krita.exe", "导出 cat.png"), None);
    }

    #[test]
    fn ps_document_name_keeps_whole_file_name() {
        assert_eq!(ps_document_name("角色 - 草稿.psd @ 50% (RGB/8) *"), "角色 - 草稿.psd");
        assert_eq!(ps_document_name("[wip] cat.psd @ 25% (Layer 1, RGB/8#)"), "[wip] cat.psd");
        assert_eq!(ps_document_name("*未标题-1 @ 100% (RGB/8#)"), "未标题-1");
        assert_eq!(ps_document_name("sea.psd"), "sea.psd");
        assert!(same_document(&ps_document_name("角色 - 草稿.psd @ 50% (RGB/8)"), "角色 - 草稿.psd"));
    }

    #[test]
    fn same_document_ignores_zoom_star_and_case() {
        assert!(same_document("sea.psd", "sea.psd"));
        assert!(same_document("Sea.PSD", "sea.psd"));
        assert!(same_document("sea.psd @ 33.3% (Layer 1, RGB/8#) *", "sea.psd"));
        assert!(same_document("*未标题-1", "未标题-1"));
        assert!(!same_document("sea.psd", "moon.psd"));
        assert!(!same_document("", ""));
        assert!(!same_document("Adobe Photoshop 2027", "sea.psd"));
    }

    #[test]
    fn unsaved_documents() {
        let saved = |p: &str, t: &str| guess_from_title(p, t).unwrap().saved;
        assert!(saved("Photoshop.exe", "sky.psd @ 50% (RGB/8)"));
        assert!(saved("Photoshop.exe", "anim.gif @ 100% (RGB/8)"));
        assert!(saved("krita.exe", "[*]my cat.kra - Krita"));
        assert!(!saved("Photoshop.exe", "未标题-1 @ 100%(RGB/8) *"));
        assert!(!saved("Photoshop.exe", "Untitled-2 @ 66.7% (Layer 1, RGB/8#)"));
        assert!(!saved("CLIPStudioPaint.exe", "Page 1 - CLIP STUDIO PAINT"));
        assert!(!saved("Photoshop.exe", "v2. final @ 100% (RGB/8)"));
    }
}

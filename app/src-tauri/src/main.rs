// 发布版不弹控制台窗口
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Artikit 磁贴上的“暂停 / 继续”会带参数启动 Lapsit：没开着窗口时直接转给录制服务，不打开界面
    if lapsit_app::quick_action(std::env::args().skip(1)) {
        return;
    }
    lapsit_app::run()
}

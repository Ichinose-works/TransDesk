// 调试版和正式版一样只开窗口，不带控制台。
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    transdesk_lib::run();
}

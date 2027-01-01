#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use gles_core::theme::GlesPalette;
use gles_installer_core::{
    Progress, System, UninstallOptions, schedule_self_delete, uninstall,
};
use glescode_gui::icons::{GlesAssetSource, GlesIcon, gles_icon};
use glescode_gui::theme::{apply_palette_to_component_theme, to_hsla};
use glescode_gui::win32_util::is_system_dark_mode;
use gpui::prelude::*;
use gpui::{App, Bounds, Context, Window, WindowBounds, WindowOptions, div, px, size};
use gpui_component::Root;
use parking_lot::Mutex;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Default)]
struct SharedUninstallState {
    percent: u8,
    step: String,
    detail: String,
    running: bool,
    done: bool,
    error: Option<String>,
    removed_dir: Option<PathBuf>,
}

struct UninstallWizard {
    palette: GlesPalette,
    fallback_dir: PathBuf,
    install_dir_display: String,
    delete_user_data: bool,
    shared: Arc<Mutex<SharedUninstallState>>,
    self_delete_scheduled: bool,
}

impl UninstallWizard {
    fn new(fallback_dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let palette = if is_system_dark_mode() {
            GlesPalette::dark_modern()
        } else {
            GlesPalette::light_modern()
        };
        apply_palette_to_component_theme(&palette, cx);

        let sys = System::default_system();
        let (_, existing_dir) = sys.existing_install();
        let install_dir_display =
            existing_dir.unwrap_or_else(|| fallback_dir.to_string_lossy().to_string());

        let shared = Arc::new(Mutex::new(SharedUninstallState::default()));
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        let st = this.shared.lock().clone();
                        if st.running || st.done || st.error.is_some() {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();

        Self {
            palette,
            fallback_dir,
            install_dir_display,
            delete_user_data: false,
            shared,
            self_delete_scheduled: false,
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let mut st = self.shared.lock();
        if st.running || st.done {
            return;
        }
        st.running = true;
        st.percent = 2;
        st.step = "正在准备卸载...".into();
        st.error = None;
        drop(st);

        let fallback = self.fallback_dir.clone();
        let delete_data = self.delete_user_data;
        let shared = Arc::clone(&self.shared);
        thread::spawn(move || {
            let sys = System::default_system();
            let res = uninstall(
                &sys,
                Some(&fallback),
                UninstallOptions {
                    delete_user_data: delete_data,
                },
                |p: Progress| {
                    let mut st = shared.lock();
                    st.percent = p.percent;
                    st.step = p.step;
                    st.detail = p.detail;
                },
            );
            let mut st = shared.lock();
            st.running = false;
            match res {
                Ok(dir) => {
                    st.percent = 100;
                    st.done = true;
                    st.removed_dir = Some(dir);
                }
                Err(err) => {
                    st.error = Some(err.to_string());
                }
            }
        });
        cx.notify();
    }

    fn finish_and_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = self.shared.lock().clone();
        if st.done && !self.self_delete_scheduled {
            self.self_delete_scheduled = true;
            if let Some(dir) = st.removed_dir {
                schedule_self_delete(&dir, self.delete_user_data);
            }
        }
        window.remove_window();
        cx.quit();
    }
}

impl Render for UninstallWizard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let bg = to_hsla(p.paper);
        let rail = to_hsla(p.rail);
        let border = to_hsla(p.line);
        let text = to_hsla(p.text);
        let muted = to_hsla(p.text_muted);
        let accent = to_hsla(p.accent);
        let accent_text = to_hsla(p.accent_text);
        let danger = to_hsla(p.danger);

        let st = self.shared.lock().clone();

        div()
            .size_full()
            .bg(bg)
            .text_color(text)
            .font_family("Segoe UI")
            .flex()
            .flex_col()
            .child(
                div()
                    .px_6()
                    .py_5()
                    .bg(rail)
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(34.0))
                            .h(px(34.0))
                            .rounded(px(7.0))
                            .bg(accent)
                            .text_color(accent_text)
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("G"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).child("卸载 GlesCode"))
                            .child(div().text_xs().text_color(muted).child(format!("版本 {APP_VERSION}"))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .p_6()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .when(!st.running && !st.done && st.error.is_none(), |d| {
                        d.child(div().text_xs().text_color(muted).child(
                            "将从当前用户计算机移除 GlesCode 程序文件、右键菜单、环境变量与快捷方式。",
                        ))
                        .child(
                            div()
                                .p_3()
                                .rounded(px(7.0))
                                .bg(rail)
                                .border_1()
                                .border_color(border)
                                .text_xs()
                                .child(format!("安装位置：{}", self.install_dir_display)),
                        )
                        .child(
                            div()
                                .id("uninst-del-data")
                                .p_3()
                                .rounded(px(7.0))
                                .bg(rail)
                                .border_1()
                                .border_color(border)
                                .cursor_pointer()
                                .flex()
                                .items_start()
                                .gap_2p5()
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.delete_user_data = !this.delete_user_data;
                                    cx.notify();
                                }))
                                .child(div().text_color(accent).child(gles_icon(
                                    if self.delete_user_data {
                                        GlesIcon::CheckSquare
                                    } else {
                                        GlesIcon::SquareUnchecked
                                    },
                                    15.0,
                                )))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child("同时删除扩展与个人配置数据"))
                                        .child(div().text_size(px(11.0)).text_color(muted).child("删除 %LOCALAPPDATA%\\GlesCode 目录（默认保留）")),
                                ),
                        )
                    })
                    .when(st.running, |d| {
                        d.child(div().text_sm().child(format!("{} ({}%)", st.step, st.percent)))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(10.0))
                                    .rounded(px(5.0))
                                    .bg(border)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(st.percent as f32 / 100.0))
                                            .bg(accent),
                                    ),
                            )
                            .child(div().text_xs().text_color(muted).child(st.detail.clone()))
                    })
                    .when(st.done, |d| {
                        d.child(div().text_lg().font_weight(gpui::FontWeight::BOLD).child("卸载完成"))
                            .child(div().text_xs().text_color(muted).child(
                                "GlesCode 程序文件、快捷方式与注册表项已清理。点击“完成”后卸载器本体和已空的安装目录将自动清除。",
                            ))
                    })
                    .when_some(st.error.clone(), |d, err| {
                        d.child(div().text_lg().font_weight(gpui::FontWeight::BOLD).text_color(danger).child("卸载失败"))
                            .child(div().text_xs().text_color(danger).child(err))
                            .child(div().text_xs().text_color(muted).child("已中止后续清理，不会删除目录或无关文件。"))
                    }),
            )
            .child(
                div()
                    .h(px(60.0))
                    .px_6()
                    .bg(rail)
                    .border_t_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(muted).child("不会修改或删除您的项目文件"))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .when(!st.running && !st.done && st.error.is_none(), |d| {
                                d.child(
                                    div()
                                        .id("uninst-cancel")
                                        .px_4()
                                        .py_1p5()
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(border)
                                        .bg(bg)
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_click(|_, window, cx| {
                                            window.remove_window();
                                            cx.quit();
                                        })
                                        .child("取消"),
                                )
                            })
                            .when(!st.running, |d| {
                                d.child(
                                    div()
                                        .id("uninst-action")
                                        .px_5()
                                        .py_1p5()
                                        .rounded(px(6.0))
                                        .bg(accent)
                                        .text_color(accent_text)
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let s = this.shared.lock().clone();
                                            if s.done || s.error.is_some() {
                                                this.finish_and_quit(window, cx);
                                            } else {
                                                this.start(cx);
                                            }
                                        }))
                                        .child(if st.done {
                                            "完成"
                                        } else if st.error.is_some() {
                                            "关闭"
                                        } else {
                                            "卸载"
                                        }),
                                )
                            }),
                    ),
            )
    }
}

fn main() {
    let mut silent = false;
    let mut delete_data = false;
    for a in std::env::args().skip(1) {
        match a.to_ascii_lowercase().as_str() {
            "/s" | "/silent" => silent = true,
            "/deletedata" => delete_data = true,
            _ => {}
        }
    }

    let exe = std::env::current_exe().unwrap_or_default();
    let is_uninstaller = exe
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Uninstall.exe"));
    if !is_uninstaller {
        eprintln!("无法确认卸载器文件位置");
        std::process::exit(1);
    }
    let fallback_dir = exe.parent().map(PathBuf::from).unwrap_or_default();

    if silent {
        let sys = System::default_system();
        match uninstall(
            &sys,
            Some(&fallback_dir),
            UninstallOptions {
                delete_user_data: delete_data,
            },
            |_| {},
        ) {
            Ok(dir) => {
                schedule_self_delete(&dir, delete_data);
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }

    gpui_platform::application()
        .with_assets(GlesAssetSource)
        .run(move |cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(600.0), px(460.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(540.0), px(420.0))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("卸载 GlesCode");
                let view = cx.new(|cx| UninstallWizard::new(fallback_dir, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .detach();
        cx.activate(true);
    });
}

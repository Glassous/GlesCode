#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use gles_core::theme::GlesPalette;
use gles_installer_core::{
    Options, Progress, System, default_install_dir, disk_free_bytes, has_running_processes,
    install, payload_uncompressed_size, validate_install_dir,
};
use glescode_gui::folder_picker::{FolderPickerView, PickMode};
use glescode_gui::icons::{GlesAssetSource, GlesIcon, gles_icon};
use glescode_gui::theme::{apply_palette_to_component_theme, to_hsla, to_hsla_alpha};
use glescode_gui::win32_util::is_system_dark_mode;
use gpui::prelude::*;
use gpui::{App, Bounds, Context, Entity, Window, WindowBounds, WindowOptions, div, px, size};
use gpui_component::Root;
use gpui_component::input::{Input, InputEvent, InputState};
use parking_lot::Mutex;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(feature = "installer-payload")]
static PAYLOAD_ZIP: &[u8] = include_bytes!("../../payload.zip");

#[cfg(not(feature = "installer-payload"))]
static PAYLOAD_ZIP: &[u8] = &[];

fn parse_args() -> (bool, Option<String>) {
    let mut silent = false;
    let mut dir = None;
    for a in std::env::args().skip(1) {
        let lower = a.to_ascii_lowercase();
        if lower == "/s" || lower == "/silent" {
            silent = true;
        } else if lower.starts_with("/d=") || lower.starts_with("-d=") {
            dir = Some(a[3..].trim().trim_matches('"').to_string());
        }
    }
    (silent, dir)
}

fn resolve_silent_options(sys: &System, dir_arg: Option<String>) -> Options {
    let (existing_manifest, old_dir) = sys.existing_install();
    let dir = dir_arg
        .or(old_dir)
        .unwrap_or_else(|| default_install_dir().to_string_lossy().to_string());
    if let Some(m) = existing_manifest {
        let mut kept = m.options;
        kept.dir = dir;
        kept
    } else {
        Options::defaults_for(dir)
    }
}

#[derive(Clone, Default)]
struct SharedInstallState {
    percent: u8,
    step: String,
    detail: String,
    running: bool,
    done: bool,
    cancelled: bool,
    error: Option<String>,
    installed_dir: Option<String>,
}

struct SetupWizard {
    palette: GlesPalette,
    step: usize, // 0..=4
    dir_input: Entity<InputState>,
    dir_error: Option<String>,
    opts: Options,
    launch_after: bool,
    running_detected: bool,
    close_running_confirmed: bool,
    shared: Arc<Mutex<SharedInstallState>>,
    cancel_flag: Arc<AtomicBool>,
    folder_picker: Option<Entity<FolderPickerView>>,
}

impl SetupWizard {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let palette = if is_system_dark_mode() {
            GlesPalette::dark_modern()
        } else {
            GlesPalette::light_modern()
        };
        apply_palette_to_component_theme(&palette, cx);

        let sys = System::default_system();
        let (existing_manifest, old_dir) = sys.existing_install();
        let default_dir = old_dir
            .unwrap_or_else(|| default_install_dir().to_string_lossy().to_string());
        let opts = existing_manifest
            .map(|m| {
                let mut o = m.options;
                o.dir = default_dir.clone();
                o
            })
            .unwrap_or_else(|| Options::defaults_for(default_dir.clone()));

        let dir_input = cx.new(|cx| InputState::new(window, cx).default_value(default_dir));
        cx.subscribe_in(&dir_input, window, |this, ed, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                this.opts.dir = ed.read(cx).value().to_string();
                this.dir_error = validate_install_dir(&System::default_system(), &this.opts.dir)
                    .err()
                    .map(|e| e.to_string());
                cx.notify();
            }
        })
        .detach();

        let shared = Arc::new(Mutex::new(SharedInstallState::default()));
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        let st = this.shared.lock().clone();
                        if st.done && this.step == 3 {
                            this.step = 4;
                        }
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
            step: 0,
            dir_input,
            dir_error: None,
            opts,
            launch_after: true,
            running_detected: false,
            close_running_confirmed: false,
            shared,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            folder_picker: None,
        }
    }

    fn start_install(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = validate_install_dir(&System::default_system(), &self.opts.dir) {
            self.dir_error = Some(err.to_string());
            self.step = 1;
            cx.notify();
            return;
        }
        if has_running_processes(&PathBuf::from(&self.opts.dir)) && !self.close_running_confirmed {
            self.running_detected = true;
            cx.notify();
            return;
        }
        self.running_detected = false;
        self.step = 3;
        self.cancel_flag.store(false, Ordering::SeqCst);
        {
            let mut st = self.shared.lock();
            *st = SharedInstallState {
                percent: 1,
                step: "准备安装".into(),
                detail: "正在初始化安装流程".into(),
                running: true,
                ..Default::default()
            };
        }

        let opts = self.opts.clone();
        let shared = Arc::clone(&self.shared);
        let cancel = Arc::clone(&self.cancel_flag);
        let close_running = self.close_running_confirmed;
        thread::spawn(move || {
            let sys = System::default_system();
            let res = install(
                &sys,
                opts,
                APP_VERSION,
                PAYLOAD_ZIP,
                close_running,
                Some(&cancel),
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
                Ok(m) => {
                    st.percent = 100;
                    st.done = true;
                    st.installed_dir = Some(m.install_dir);
                }
                Err(err) => {
                    let msg = err.to_string();
                    if msg.contains("已取消") {
                        st.cancelled = true;
                    }
                    st.error = Some(msg);
                }
            }
        });
        cx.notify();
    }

    fn open_browse_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = cx.entity().downgrade();
        let palette = self.palette.clone();
        let cur = PathBuf::from(&self.opts.dir);
        let picker = cx.new(|cx| {
            let ok_p = parent.clone();
            let cancel_p = parent;
            FolderPickerView::new(
                PickMode::Folder,
                "GlesCode · 选择安装位置",
                "选择此目录",
                Some(&cur),
                palette,
                move |chosen, window, cx| {
                    let _ = ok_p.update(cx, |wiz, cx| {
                        wiz.folder_picker = None;
                        let s = gles_core::normalize_display_path(&chosen);
                        wiz.opts.dir = s.clone();
                        wiz.dir_input.update(cx, |ed, cx| ed.set_value(s, window, cx));
                        wiz.dir_error =
                            validate_install_dir(&System::default_system(), &wiz.opts.dir)
                                .err()
                                .map(|e| e.to_string());
                        cx.notify();
                    });
                },
                move |_w, cx| {
                    let _ = cancel_p.update(cx, |wiz, cx| {
                        wiz.folder_picker = None;
                        cx.notify();
                    });
                },
                window,
                cx,
            )
        });
        self.folder_picker = Some(picker);
        cx.notify();
    }
}

impl Render for SetupWizard {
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
        let steps = ["欢迎", "安装位置", "集成选项", "安装进度", "完成"];
        let free_mb = disk_free_bytes(&PathBuf::from(&self.opts.dir))
            .map(|b| b / (1024 * 1024))
            .unwrap_or(0);
        let need_mb = payload_uncompressed_size(PAYLOAD_ZIP)
            .map(|b| (b / (1024 * 1024)).max(1))
            .unwrap_or(1);

        div()
            .size_full()
            .bg(bg)
            .text_color(text)
            .font_family("Segoe UI")
            .flex()
            .relative()
            // 左侧步骤栏
            .child(
                div()
                    .w(px(230.0))
                    .h_full()
                    .bg(rail)
                    .border_r_1()
                    .border_color(border)
                    .p_6()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .mb_1()
                            .child(
                                div()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(6.0))
                                    .bg(accent)
                                    .text_color(accent_text)
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child("G"),
                            )
                            .child(div().text_xl().font_weight(gpui::FontWeight::BOLD).child("GlesCode")),
                    )
                    .child(div().text_xs().text_color(muted).mb_6().child(format!("版本 {APP_VERSION} · 纯 Rust")))
                    .child(div().flex().flex_col().gap_3().children(steps.iter().enumerate().map(|(i, label)| {
                        let active = i == self.step;
                        let done = i < self.step;
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .w(px(24.0))
                                    .h(px(24.0))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(if active || done { accent } else { border })
                                    .bg(if done { accent } else { bg })
                                    .text_color(if done {
                                        accent_text
                                    } else if active {
                                        accent
                                    } else {
                                        muted
                                    })
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(done, |d| d.child(gles_icon(GlesIcon::Check, 12.0)))
                                    .when(!done, |d| d.child((i + 1).to_string())),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if active { text } else { muted })
                                    .when(active, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                                    .child(*label),
                            )
                    })))
                    .child(div().mt_auto().text_xs().text_color(muted).child("当前用户安装 · 免管理员权限")),
            )
            // 右侧主内容 + 底部按钮栏
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .p_8()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .when(self.running_detected, |d| {
                                d.child(
                                    div()
                                        .p_3()
                                        .rounded(px(8.0))
                                        .border_1()
                                        .border_color(danger)
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_xs()
                                        .child("检测到 GlesCode 正在运行，继续安装将自动关闭它。")
                                        .child(
                                            div()
                                                .id("setup-force-close")
                                                .px_2p5()
                                                .py_1()
                                                .rounded(px(5.0))
                                                .bg(danger)
                                                .text_color(gpui::white())
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.close_running_confirmed = true;
                                                    this.start_install(cx);
                                                }))
                                                .child("关闭并继续"),
                                        ),
                                )
                            })
                            .child(match self.step {
                                0 => div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(div().text_2xl().font_weight(gpui::FontWeight::BOLD).child("欢迎使用 GlesCode 安装向导"))
                                    .child(div().text_sm().text_color(muted).child("100% 纯 Rust 原生 GPU 加速的 Windows 轻量代码编辑器"))
                                    .child(div().mt_2().p_4().rounded(px(8.0)).bg(rail).border_1().border_color(border).text_xs().child(
                                        "• 零 WebView、零 Electron、零 Node.js，启动迅速且低内存占用\n• 内置 Tree-sitter 多语言高亮、全局搜索、Git 暂存提交、并排 Diff 与 ConPTY 终端\n• 支持 Zed WASM 扩展生态与工作区安全信任模型\n• 安装到当前用户目录，无需管理员权限",
                                    ))
                                    .into_any_element(),
                                1 => div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(div().text_2xl().font_weight(gpui::FontWeight::BOLD).child("选择安装位置"))
                                    .child(div().text_sm().text_color(muted).child("请选择空目录，或现有 GlesCode 安装目录执行覆盖升级。"))
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .child(div().flex_1().child(Input::new(&self.dir_input)))
                                            .child(
                                                div()
                                                    .id("setup-browse")
                                                    .px_4()
                                                    .py_2()
                                                    .rounded(px(6.0))
                                                    .border_1()
                                                    .border_color(border)
                                                    .bg(rail)
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.open_browse_picker(window, cx);
                                                    }))
                                                    .child("浏览..."),
                                            ),
                                    )
                                    .child(div().text_xs().text_color(muted).child(format!(
                                        "所需空间：约 {need_mb} MB · 目标磁盘可用：{free_mb} MB"
                                    )))
                                    .when_some(self.dir_error.clone(), |d, err| {
                                        d.child(div().text_xs().text_color(danger).child(err))
                                    })
                                    .into_any_element(),
                                2 => {
                                    let opt_row = |id: &'static str, checked: bool, title: &'static str, desc: &'static str| {
                                        div()
                                            .id(id)
                                            .p_3()
                                            .rounded(px(8.0))
                                            .bg(rail)
                                            .border_1()
                                            .border_color(border)
                                            .cursor_pointer()
                                            .flex()
                                            .items_start()
                                            .gap_3()
                                            .child(div().text_color(accent).child(gles_icon(
                                                if checked {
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
                                                    .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                                                    .child(div().text_xs().text_color(muted).child(desc)),
                                            )
                                    };
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2p5()
                                        .child(div().text_2xl().font_weight(gpui::FontWeight::BOLD).child("选择系统集成选项"))
                                        .child(div().text_xs().text_color(muted).child("所有写入均位于当前用户 (HKCU) 范围。"))
                                        .child(
                                            opt_row("opt-path", self.opts.add_to_path, "添加到用户 PATH 环境变量", "安装后可在终端直接运行 GlesCode 命令")
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.opts.add_to_path = !this.opts.add_to_path;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            opt_row("opt-ctx", self.opts.context_menu, "添加右键菜单“使用 GlesCode 打开”", "在文件夹或空白处右键即可快速打开")
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.opts.context_menu = !this.opts.context_menu;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            opt_row("opt-assoc", self.opts.file_assoc, "注册常见代码文件到“打开方式”", "加入 34 种常见代码文件打开方式，不修改默认关联")
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.opts.file_assoc = !this.opts.file_assoc;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            opt_row("opt-desk", self.opts.desktop_shortcut, "创建桌面快捷方式", "同时始终创建开始菜单快捷方式与卸载入口")
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.opts.desktop_shortcut = !this.opts.desktop_shortcut;
                                                    cx.notify();
                                                })),
                                        )
                                        .into_any_element()
                                }
                                3 => div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(div().text_2xl().font_weight(gpui::FontWeight::BOLD).child(if st.error.is_some() {
                                        "安装未完成"
                                    } else {
                                        "正在安装 GlesCode"
                                    }))
                                    .child(div().text_xs().text_color(muted).child(format!("{} ({}%)", st.step, st.percent)))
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
                                    .when_some(st.error.clone(), |d, err| {
                                        d.child(div().text_xs().text_color(danger).child(err))
                                    })
                                    .into_any_element(),
                                _ => div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .child(div().text_2xl().font_weight(gpui::FontWeight::BOLD).child("安装完成"))
                                    .child(div().text_sm().text_color(muted).child(format!(
                                        "GlesCode 已成功安装到：{}",
                                        st.installed_dir.as_deref().unwrap_or(&self.opts.dir)
                                    )))
                                    .child(
                                        div()
                                            .id("setup-launch-toggle")
                                            .mt_2()
                                            .p_3()
                                            .rounded(px(8.0))
                                            .bg(rail)
                                            .border_1()
                                            .border_color(border)
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                this.launch_after = !this.launch_after;
                                                cx.notify();
                                            }))
                                            .child(div().text_color(accent).child(gles_icon(
                                                if self.launch_after {
                                                    GlesIcon::CheckSquare
                                                } else {
                                                    GlesIcon::SquareUnchecked
                                                },
                                                15.0,
                                            )))
                                            .child(div().text_sm().child("立即启动 GlesCode")),
                                    )
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .h(px(62.0))
                            .px_6()
                            .bg(rail)
                            .border_t_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().text_color(muted).child(if PAYLOAD_ZIP.is_empty() {
                                "开发构建（未嵌入安装包负载）"
                            } else {
                                "无需管理员权限"
                            }))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .when(self.step < 4, |d| {
                                        d.child(
                                            div()
                                                .id("setup-cancel")
                                                .px_4()
                                                .py_1p5()
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(border)
                                                .bg(bg)
                                                .text_xs()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    if this.shared.lock().running {
                                                        this.cancel_flag.store(true, Ordering::SeqCst);
                                                    } else {
                                                        window.remove_window();
                                                        cx.quit();
                                                    }
                                                }))
                                                .child("取消"),
                                        )
                                    })
                                    .when(self.step == 1 || self.step == 2, |d| {
                                        d.child(
                                            div()
                                                .id("setup-back")
                                                .px_4()
                                                .py_1p5()
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(border)
                                                .bg(bg)
                                                .text_xs()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _w, cx| {
                                                    this.step = this.step.saturating_sub(1);
                                                    cx.notify();
                                                }))
                                                .child("上一步"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("setup-next")
                                            .px_5()
                                            .py_1p5()
                                            .rounded(px(6.0))
                                            .bg(accent)
                                            .text_color(accent_text)
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| match this.step {
                                                0 => {
                                                    this.step = 1;
                                                    cx.notify();
                                                }
                                                1 => {
                                                    match validate_install_dir(&System::default_system(), &this.opts.dir) {
                                                        Ok(()) => {
                                                            this.dir_error = None;
                                                            this.step = 2;
                                                        }
                                                        Err(err) => this.dir_error = Some(err.to_string()),
                                                    }
                                                    cx.notify();
                                                }
                                                2 => this.start_install(cx),
                                                3 if !this.shared.lock().running => {
                                                    this.step = 1;
                                                    cx.notify();
                                                }
                                                4 => {
                                                    if this.launch_after {
                                                        let dir = this
                                                            .shared
                                                            .lock()
                                                            .installed_dir
                                                            .clone()
                                                            .unwrap_or_else(|| this.opts.dir.clone());
                                                        let _ = Command::new(PathBuf::from(dir).join("GlesCode.exe"))
                                                            .spawn();
                                                    }
                                                    window.remove_window();
                                                    cx.quit();
                                                }
                                                _ => {}
                                            }))
                                            .child(match self.step {
                                                0 | 1 => "下一步",
                                                2 => "开始安装",
                                                3 => "返回重试",
                                                _ => "完成",
                                            }),
                                    ),
                            ),
                    ),
            )
            .when_some(self.folder_picker.clone(), |d, picker| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(to_hsla_alpha(p.paper, 0.72))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .w(px(800.0))
                                .h(px(520.0))
                                .rounded(px(10.0))
                                .overflow_hidden()
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .child(picker),
                        ),
                )
            })
    }
}

fn main() {
    let (silent, dir_arg) = parse_args();
    if silent {
        let sys = System::default_system();
        let opts = resolve_silent_options(&sys, dir_arg);
        if let Err(err) = install(&sys, opts, APP_VERSION, PAYLOAD_ZIP, true, None, |_| {}) {
            eprintln!("{err}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }

    gpui_platform::application()
        .with_assets(GlesAssetSource)
        .run(|cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(900.0), px(620.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(820.0), px(560.0))),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("GlesCode 安装向导");
                let view = cx.new(|cx| SetupWizard::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .detach();
        cx.activate(true);
    });
}

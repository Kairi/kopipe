use crate::{KopipeWindow, SecretApprovalPrompt, bind_kopipe_keys, hex_alpha, popup, simple_view};
use gpui_kit::component::Theme;
#[cfg(target_os = "linux")]
use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::*;
use kopipe_app::CategoryTab;
use kopipe_core::{KopipeConfig, ThemePalette, UiConfig, WindowContext};
use kopipe_ipc::{
    UiCommand, UiResponse, bind_ui_listener, default_ui_socket_path, handle_ui_connection,
    one_shot_socket_path,
};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

pub(crate) fn apply_font_size_to_window(font_size: f32, window: &mut Window, cx: &mut App) {
    let clamped = font_size.clamp(UiConfig::MIN_FONT_SIZE, UiConfig::MAX_FONT_SIZE);
    window.set_rem_size(px(clamped));
    let theme = Theme::global_mut(cx);
    theme.font_size = px(clamped);
    theme.mono_font_size = px((clamped * 0.8125).clamp(10.0, 20.0));
}

pub(crate) fn fit_popup_size_to_display(
    requested_w: f32,
    requested_h: f32,
    display_size: Option<gpui_kit::Size<Pixels>>,
) -> (f32, f32) {
    let Some(disp) = display_size else {
        return (requested_w, requested_h);
    };
    let max_w = (f32::from(disp.width) - 64.0).max(1.0);
    let max_h = (f32::from(disp.height) - 80.0).max(1.0);
    (requested_w.min(max_w), requested_h.min(max_h))
}

#[cfg(target_os = "linux")]
pub(crate) fn linux_popup_kind(placement: Option<kopipe_core::PopupPlacement>, floats: bool) -> WindowKind {
    // Superwhisper targets the active xdg_toplevel and refuses to paste while
    // an exclusive layer holds the keyboard on behalf of another window.
    if floats {
        return WindowKind::PopUp;
    }

    let (anchor, margin, exclusive_zone) = if let Some(pos) = placement {
        // GPUI Component draws a 20px client shadow inside the Wayland surface.
        const INSET: f32 = 20.;
        (
            Anchor::TOP | Anchor::LEFT,
            Some((px(pos.top - INSET), px(0.), px(0.), px(pos.left - INSET))),
            Some(px(-1.0)),
        )
    } else {
        (Anchor::empty(), None, None)
    };
    WindowKind::LayerShell(LayerShellOptions {
        namespace: "kopipe".to_string(),
        layer: Layer::Overlay,
        anchor,
        exclusive_zone,
        exclusive_edge: None,
        margin,
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn open_kopipe_window_mode(
    palette: ThemePalette,
    target_window: Option<WindowContext>,
    initial_tab: CategoryTab,
    details: bool,
    welcome: bool,
    resident: bool,
    approval: Option<(SecretApprovalPrompt, std::time::Instant)>,
    cx: &mut App,
) -> Task<Option<popup::ResidentPopup>> {
    let cfg = KopipeConfig::load_or_default();
    let open_welcome = (welcome || kopipe_core::is_onboarding_pending()) && approval.is_none();
    // Wayland may expose outputs without designating a primary display.
    let display_size = cx.primary_display().map(|d| d.visible_bounds().size).or_else(|| {
        cx.displays().iter().map(|d| d.visible_bounds().size).reduce(|a, b| a.min(&b))
    });
    let full = (cfg.ui.clamped_width(), cfg.ui.clamped_height());
    let first = if initial_tab == CategoryTab::All && !details && !open_welcome {
        simple_view::window_size(cfg.ui.clamped_font_size(), full)
    } else {
        full
    };
    // Only Hyprland can move an open popup. Elsewhere the caret needs room for the full
    // size from the start.
    let (near_w, near_h) = if cfg!(target_os = "linux") { first } else { full };
    let placement = kopipe_platform::resolve_popup_position(&cfg.ui.position, near_w, near_h);

    #[cfg(target_os = "linux")]
    let (placement, kind, hyprland_click_focus) = {
        let floats = placement.is_some_and(kopipe_platform::prepare_hyprland_popup);
        let placement = if floats { placement } else { placement.map(|p| p.resized(full.0, full.1)) };
        (placement, linux_popup_kind(placement, floats), floats)
    };
    #[cfg(not(target_os = "linux"))]
    let (kind, hyprland_click_focus) = (WindowKind::PopUp, false);

    let room = placement
        .map(|p| (p.width, p.height))
        .unwrap_or_else(|| fit_popup_size_to_display(full.0, full.1, display_size));
    let (win_w, win_h) = (first.0.min(room.0), first.1.min(room.1));
    let mut initial_bounds = Bounds::centered(None, size(px(win_w), px(win_h)), cx);
    if let Some(pos) = placement.filter(|_| cfg!(target_os = "windows")) {
        initial_bounds.origin = Point::new(px(pos.left), px(pos.top));
    } else if let Some(display) = cx.primary_display().map(|d| d.visible_bounds()) {
        let x = simple_view::centered_start(f32::from(display.size.width), win_w, room.0);
        let y = simple_view::centered_start(f32::from(display.size.height), win_h, room.1);
        initial_bounds.origin.x = display.left() + px(x);
        // macOS resizes a window from its bottom left corner, other systems from the top left.
        initial_bounds.origin.y =
            if cfg!(target_os = "macos") { display.bottom() - px(y + win_h) } else { display.top() + px(y) };
    }

    let overlay_options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(initial_bounds)),
        #[cfg(target_os = "windows")]
        display_id: placement.and_then(|p| {
            cx.displays().into_iter().find(|d| {
                let origin = d.visible_bounds().origin;
                origin.x == px(p.work_area.left) && origin.y == px(p.work_area.top)
            }).map(|d| d.id())
        }),
        titlebar: None,
        // Keep the transparent Wayland surface from creation through first paint.
        #[cfg(target_os = "linux")]
        window_decorations: Some(WindowDecorations::Client),
        window_background: WindowBackgroundAppearance::Blurred,
        focus: true,
        show: true,
        kind,
        app_id: Some("kopipe".to_string()),
        ..Default::default()
    };

    let fallback_palette = palette.clone();
    let fallback_target = target_window.clone();
    let open_task = gpui_kit::open_window(overlay_options, cx, move |window, cx| {
        #[cfg(target_os = "linux")]
        window.set_window_title("Kopipe");
        cx.new(|cx| {
            let mut popup = KopipeWindow::new(
                palette.clone(),
                target_window.clone(),
                initial_tab,
                resident,
                window,
                cx,
            );
            popup.simple &= !(details || open_welcome);
            popup.hyprland_click_focus = hyprland_click_focus;
            popup.placement = placement;
            popup.fitted_size = first;
            popup.opening_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(150));
            if open_welcome {
                popup.open_onboarding(window, cx);
            }
            popup
        })
    });

    cx.spawn(async move |cx| {
        let (handle, view) = match open_task.await {
            Ok(opened) => opened,
            Err(_) => {
                let fallback_task = cx.update(|cx| {
                    let fallback_options = WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                            None,
                            size(px(win_w), px(win_h)),
                            cx,
                        ))),
                        titlebar: None,
                        window_background: WindowBackgroundAppearance::Blurred,
                        focus: true,
                        show: true,
                        kind: WindowKind::PopUp,
                        app_id: Some("kopipe".to_string()),
                        ..Default::default()
                    };
                    gpui_kit::open_window(fallback_options, cx, move |window, cx| {
                        cx.new(|cx| {
                            let mut popup = KopipeWindow::new(
                                fallback_palette.clone(),
                                fallback_target.clone(),
                                initial_tab,
                                resident,
                                window,
                                cx,
                            );
                            popup.simple &= !(details || open_welcome);
                            popup.hyprland_click_focus = hyprland_click_focus;
                            if open_welcome {
                                popup.open_onboarding(window, cx);
                            }
                            popup
                        })
                    })
                });
                match fallback_task.await {
                    Ok(opened) => opened,
                    Err(_) => {
                        if hyprland_click_focus {
                            kopipe_platform::release_hyprland_popup();
                        }
                        return None;
                    }
                }
            }
        };
        let popup = popup::ResidentPopup::new(handle, &view);
        handle.update(cx, |_, window, cx| {
            gpui_kit::base::Root::update(window, cx, |root, _, cx| {
                root.style().background = Some(gpui_kit::transparent_black().into());
                cx.notify();
            });
            let weak = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                weak.update(cx, |this, cx| this.allow_popup_close(window, cx))
                    .unwrap_or(true)
            });
            if let Some((prompt, received)) = approval {
                view.update(cx, |this, cx| this.request_secret_approval(prompt, received, window, cx));
            }
        }).ok()?;
        Some(popup)
    })
}

pub fn run_ui(target_window: Option<WindowContext>, initial_tab: CategoryTab) -> anyhow::Result<()> {
    run_popup(Some(initial_tab), false, false, target_window, false)
}

/// Launch the interactive first-run onboarding & tutorial window.
pub fn run_ui_welcome(target_window: Option<WindowContext>, one_shot: bool) -> anyhow::Result<()> {
    run_popup(Some(CategoryTab::All), true, true, target_window, !one_shot)
}

struct SocketCleanupGuard(PathBuf);

impl Drop for SocketCleanupGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Run a persistent, pre-warmed GPUI process that stays resident in the background
/// with `QuitMode::Explicit`, keeping the Wayland connection, wgpu/Vulkan device,
/// font cache, and Romaji dictionary warm so `kopipe toggle` opens in milliseconds.
pub fn run_ui_server(
    initial_open: Option<CategoryTab>,
    details: bool,
    initial_target: Option<WindowContext>,
) -> anyhow::Result<()> {
    run_popup(initial_open, details, false, initial_target, true)
}

fn run_popup(
    initial_open: Option<CategoryTab>,
    details: bool,
    welcome: bool,
    initial_target: Option<WindowContext>,
    resident: bool,
) -> anyhow::Result<()> {
    let sock_path = if resident { default_ui_socket_path() } else { one_shot_socket_path() };
    let listener = bind_ui_listener(&sock_path)?;
    let mut cleanup = Some(SocketCleanupGuard(sock_path));
    if resident {
        thread::spawn(kopipe_core::warm_romaji_dictionary);
    }

    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        loop {
            let Ok(stream) = listener.accept() else {
                continue;
            };
            let tx = tx.clone();
            let _ = handle_ui_connection(stream, move |cmd| match cmd {
                UiCommand::Ping => UiResponse::Pong,
                other if !resident && other != UiCommand::Close => UiResponse::Error {
                    message: "one-shot popup accepts close requests only".into(),
                },
                other => {
                    if tx.send((other, std::time::Instant::now())).is_ok() {
                        UiResponse::Ok
                    } else {
                        UiResponse::Error {
                            message: "UI event loop closed".to_string(),
                        }
                    }
                }
            });
        }
    });

    gpui_kit::application()
        .with_quit_mode(if resident { QuitMode::Explicit } else { QuitMode::LastWindowClosed })
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            configure_system_fonts(cx);
            bind_kopipe_keys(cx);

            // A one-shot process can stay alive while its external editor is
            // open. Stop routing toggles to it as soon as the popup is gone.
            cx.on_window_closed(move |_, _| {
                if !resident {
                    cleanup.take();
                }
            }).detach();
            let initial = initial_open.map(|tab| {
                let palette = kopipe_platform::load_platform_theme();
                open_kopipe_window_mode(palette, initial_target, tab, details, welcome, resident, None, cx)
            });
            cx.spawn(async move |cx| {
                let mut active = match initial {
                    Some(opening) => opening.await,
                    None => None,
                };
                let mut rx = rx;
                loop {
                    let (cmd_opt, returned_rx) = cx
                        .background_executor()
                        .spawn(async move {
                            let cmd = rx.recv().ok();
                            (cmd, rx)
                        })
                        .await;
                    rx = returned_rx;
                    let Some((cmd, received)) = cmd_opt else {
                        break;
                    };
                    let opening = cx.update(|cx| popup::dispatch(&mut active, cmd, received, cx));
                    if let Some(opening) = opening {
                        active = opening.await;
                    }
                }
            })
            .detach();
        });

    Ok(())
}

pub const EMBEDDED_FONT_FAMILY: &str = "OpenMono Nerd";
pub const EMBEDDED_CJK_FONT_FAMILY: &str = "Noto Sans Mono CJK JP";

const EMBEDDED_FONT_BOLD: &[u8] = include_bytes!("../assets/fonts/OpenMonoNerd-Bold.ttf");
const EMBEDDED_FONT_CJK: &[u8] = include_bytes!("../assets/fonts/NotoSansMonoCJKjp-VF.otf");

pub(crate) const EMBEDDED_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/OpenMonoNerd-Regular.ttf"),
    include_bytes!("../assets/fonts/OpenMonoNerd-Medium.ttf"),
    include_bytes!("../assets/fonts/OpenMonoNerd-SemiBold.ttf"),
    EMBEDDED_FONT_BOLD,
    EMBEDDED_FONT_CJK,
];

pub(crate) const ANNOTATION_FONTS: &[&[u8]] = &[EMBEDDED_FONT_BOLD, EMBEDDED_FONT_CJK];

pub(crate) fn popup_palette(preset: &str, platform: ThemePalette, cx: &mut App) -> ThemePalette {
    let palette = ThemePalette::resolve_with_preset(preset, platform);
    let colors = &mut Theme::global_mut(cx).colors;
    colors.background = rgb(palette.surface).into();
    colors.foreground = rgb(palette.foreground).into();
    colors.muted_foreground = rgb(palette.muted).into();
    colors.input = rgb(palette.border).into();
    colors.border = rgb(palette.border).into();
    colors.ring = rgb(palette.accent).into();
    colors.caret = rgb(palette.accent).into();
    colors.selection = hex_alpha(palette.accent, 0.32).into();
    colors.popover = rgb(palette.surface).into();
    colors.popover_foreground = rgb(palette.foreground).into();
    palette
}

pub(crate) fn configure_system_fonts(cx: &mut App) {
    // Remove gpui-component's default light-colored 1px client-side window border.
    Theme::global_mut(cx).colors.window_border = gpui_kit::transparent_black();

    let embedded_fonts = EMBEDDED_FONTS
        .iter()
        .map(|bytes| std::borrow::Cow::Borrowed(*bytes))
        .collect();
    let _ = cx.text_system().add_fonts(embedded_fonts);

    let theme = Theme::global_mut(cx);
    theme.font_family = EMBEDDED_FONT_FAMILY.into();
    theme.mono_font_family = EMBEDDED_FONT_FAMILY.into();
}

/// Best-effort extraction of an existing working directory path from the active terminal window title
/// (e.g., `kairi@host: ~/kopipe`, `~/projects/app — zsh`, or `C:\Users\kairi\kopipe`).
pub(crate) fn detect_active_terminal_cwd(target: Option<&WindowContext>) -> Option<String> {
    let win = target?;
    let title = win.title.trim();
    if title.is_empty() {
        return None;
    }
    let home = kopipe_core::user_home_dir();
    for raw_tok in title.split(|c: char| c.is_whitespace() || matches!(c, '|' | '—' | '–')) {
        let tok = raw_tok.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ':' | ','));
        if tok.is_empty() {
            continue;
        }
        let candidate = if let Some(rest) = tok.strip_prefix("~/").or_else(|| tok.strip_prefix("~\\"))
        {
            home.as_ref().map(|h| h.join(rest))
        } else if tok == "~" {
            home.clone()
        } else if tok.starts_with('/') || (tok.len() >= 3 && tok.as_bytes()[1] == b':') {
            Some(PathBuf::from(tok))
        } else {
            None
        };
        if let Some(path) = candidate
            && path.is_dir()
        {
            return Some(path.to_string_lossy().to_string());
        }
    }
    None
}

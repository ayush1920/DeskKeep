use deskkeep::config::BackdropKind;
use deskkeep::panel::PanelMode;
use deskkeep::tasks::UsageHistory;
use deskkeep::ui::{
    MainTab, Palette, TreeAction, compact_input, flat_button_sized, keyboard_activated, nav_tab,
    slim_slider, toggle_switch, tree_disclosure_btn, usage_graph,
};
use eframe::egui;

fn key_event(key: egui::Key, shift: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            shift,
            ..Default::default()
        },
    }
}

fn run_frame(ctx: &egui::Context, events: Vec<egui::Event>, f: impl FnOnce(&mut egui::Ui)) {
    let mut f = Some(f);
    let raw = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(448.0, 626.0),
        )),
        ..Default::default()
    };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(func) = f.take() {
                func(ui);
            }
        });
    });
}

#[test]
fn tab_moves_focus_and_enter_activates() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);

    let step = |events| -> (bool, bool, bool, bool) {
        let (mut fa, mut fb, mut ca, mut cb) = (false, false, false, false);
        run_frame(&ctx, events, |ui| {
            let ra = flat_button_sized(ui, "A", 80.0, 24.0, false, false, &p);
            let rb = flat_button_sized(ui, "B", 80.0, 24.0, false, false, &p);
            fa = ra.has_focus();
            fb = rb.has_focus();
            ca = keyboard_activated(ui, &ra);
            cb = keyboard_activated(ui, &rb);
        });
        (fa, fb, ca, cb)
    };

    let _ = step(vec![]);
    let (fa, fb, _, _) = step(vec![key_event(egui::Key::Tab, false)]);
    assert!(fa && !fb);

    let (fa, fb, _, _) = step(vec![key_event(egui::Key::Tab, false)]);
    assert!(!fa && fb);

    let (_, _, ca, cb) = step(vec![key_event(egui::Key::Enter, false)]);
    assert!(cb && !ca);

    let _ = step(vec![key_event(egui::Key::Tab, true)]);
    let (fa, fb, _, _) = step(vec![]);
    assert!(fa && !fb);

    let (_, _, ca, _) = step(vec![key_event(egui::Key::Space, false)]);
    assert!(ca);
}

#[test]
fn volume_slider_snaps_to_two_on_arrows_and_stays_focused() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut vol = 55.0_f32;

    let step = |vol: &mut f32, events| -> (bool, bool, bool) {
        let (mut sf, mut of, mut ch) = (false, false, false);
        run_frame(&ctx, events, |ui| {
            let (rs, kc) = slim_slider(ui, vol, 0.0, 150.0, 2.0, false, &p);
            let ro = flat_button_sized(ui, "Next", 60.0, 24.0, false, false, &p);
            sf = rs.has_focus();
            of = ro.has_focus();
            ch = kc;
        });
        (sf, of, ch)
    };

    let _ = step(&mut vol, vec![]);
    assert!(step(&mut vol, vec![key_event(egui::Key::Tab, false)]).0);
    let _ = step(&mut vol, vec![]);

    let (sf, of, ch) = step(&mut vol, vec![key_event(egui::Key::ArrowRight, false)]);
    assert_eq!(vol, 56.0);
    assert!(ch && sf && !of);

    assert!(step(&mut vol, vec![key_event(egui::Key::ArrowRight, false)]).2);
    assert_eq!(vol, 58.0);
    assert!(step(&mut vol, vec![key_event(egui::Key::ArrowLeft, false)]).2);
    assert_eq!(vol, 56.0);
    assert!(step(&mut vol, vec![key_event(egui::Key::ArrowRight, true)]).2);
    assert_eq!(vol, 66.0);

    let _ = step(&mut vol, vec![key_event(egui::Key::Home, false)]);
    assert_eq!(vol, 0.0);
    let _ = step(&mut vol, vec![key_event(egui::Key::End, false)]);
    assert_eq!(vol, 150.0);
}

#[test]
fn toggle_switch_activates_with_space_and_enter() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut on = false;

    let step = |on: &mut bool, events| {
        run_frame(&ctx, events, |ui| {
            toggle_switch(ui, on, &p);
        });
    };

    step(&mut on, vec![]);
    step(&mut on, vec![key_event(egui::Key::Tab, false)]);
    step(&mut on, vec![key_event(egui::Key::Space, false)]);
    assert!(on);
    step(&mut on, vec![key_event(egui::Key::Enter, false)]);
    assert!(!on);
}

#[test]
fn nav_tab_locks_horizontal_arrows() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut active = MainTab::Hub;

    let step = |active: &mut MainTab, events| -> bool {
        let mut f0 = false;
        run_frame(&ctx, events, |ui| {
            ui.horizontal(|ui| {
                let r0 = nav_tab(ui, MainTab::Hub, *active == MainTab::Hub, 100.0, &p);
                let _ = nav_tab(ui, MainTab::Tasks, *active == MainTab::Tasks, 100.0, &p);
                f0 = r0.has_focus();
                if r0.has_focus()
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight))
                {
                    *active = MainTab::Tasks;
                }
            });
        });
        f0
    };

    let _ = step(&mut active, vec![]);
    assert!(step(&mut active, vec![key_event(egui::Key::Tab, false)]));
    let _ = step(&mut active, vec![]);
    let _ = step(&mut active, vec![key_event(egui::Key::ArrowRight, false)]);
    assert_eq!(active, MainTab::Tasks);
}

#[test]
fn panel_segmented_buttons_cycle_with_tab_and_activate_with_enter() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut mode = PanelMode::Auto;

    let step = |mode: &mut PanelMode, events| -> [bool; 3] {
        let mut focused = [false; 3];
        run_frame(&ctx, events, |ui| {
            ui.horizontal(|ui| {
                for (i, pm) in PanelMode::all().iter().copied().enumerate() {
                    let r = flat_button_sized(ui, pm.label(), 44.0, 23.0, *mode == pm, false, &p);
                    focused[i] = r.has_focus();
                    if keyboard_activated(ui, &r) {
                        *mode = pm;
                    }
                }
            });
        });
        focused
    };

    let _ = step(&mut mode, vec![]);
    assert_eq!(
        step(&mut mode, vec![key_event(egui::Key::Tab, false)]),
        [true, false, false]
    );
    assert_eq!(
        step(&mut mode, vec![key_event(egui::Key::Tab, false)]),
        [false, true, false]
    );
    step(&mut mode, vec![key_event(egui::Key::Enter, false)]);
    assert_eq!(mode, PanelMode::On);
    assert_eq!(
        step(&mut mode, vec![key_event(egui::Key::Tab, false)]),
        [false, false, true]
    );
    step(&mut mode, vec![key_event(egui::Key::Space, false)]);
    assert_eq!(mode, PanelMode::Off);
}

#[test]
fn compact_input_keeps_single_frame_layout_on_focus() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut text = "Aeri Music".to_string();
    let mut rect_unfocused = egui::Rect::NOTHING;
    let mut rect_focused = egui::Rect::NOTHING;

    run_frame(&ctx, vec![], |ui| {
        rect_unfocused = compact_input(ui, &mut text, 86.0, "Name", false, &p).rect;
    });
    run_frame(&ctx, vec![key_event(egui::Key::Tab, false)], |ui| {
        rect_focused = compact_input(ui, &mut text, 86.0, "Name", false, &p).rect;
    });
    assert_eq!(rect_unfocused.size(), rect_focused.size());
}

#[test]
fn tree_disclosure_supports_enter_space_right_and_left_arrows() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut expanded = false;

    let step = |expanded: &mut bool, events| -> (bool, TreeAction) {
        let mut focused = false;
        let mut act = TreeAction::None;
        run_frame(&ctx, events, |ui| {
            let (r, a) = tree_disclosure_btn(ui, *expanded, &p);
            let _ = flat_button_sized(ui, "Kill", 44.0, 20.0, false, true, &p);
            focused = r.has_focus();
            act = a;
            match a {
                TreeAction::Toggle => *expanded = !*expanded,
                TreeAction::Expand => *expanded = true,
                TreeAction::Collapse => *expanded = false,
                TreeAction::None => {}
            }
        });
        (focused, act)
    };

    let _ = step(&mut expanded, vec![]);
    assert!(step(&mut expanded, vec![key_event(egui::Key::Tab, false)]).0);
    // Settle frame for horizontal arrow focus lock
    let _ = step(&mut expanded, vec![]);

    let (focused, act) = step(&mut expanded, vec![key_event(egui::Key::ArrowRight, false)]);
    assert!(focused && expanded && act == TreeAction::Expand);

    let (focused, act) = step(&mut expanded, vec![key_event(egui::Key::ArrowLeft, false)]);
    assert!(focused && !expanded && act == TreeAction::Collapse);

    let (_, act) = step(&mut expanded, vec![key_event(egui::Key::Enter, false)]);
    assert!(expanded && act == TreeAction::Toggle);

    let (_, act) = step(&mut expanded, vec![key_event(egui::Key::Space, false)]);
    assert!(!expanded && act == TreeAction::Toggle);
}

#[test]
fn usage_graph_renders_empty_and_60_second_series_cleanly() {
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut history = UsageHistory::default();

    run_frame(&ctx, vec![], |ui| {
        let r = usage_graph(ui, &history, 10.0, 80.0, &p);
        assert!((r.rect.height() - 80.0).abs() < 0.5);
    });

    for t in 0..=65 {
        history.push(t as f64, (t as f32 * 1.4) % 100.0, 48.0 + (t % 12) as f32);
    }
    run_frame(&ctx, vec![], |ui| {
        let r = usage_graph(ui, &history, 65.0, 80.0, &p);
        assert!((r.rect.height() - 80.0).abs() < 0.5);
    });
}

#[test]
fn resizable_window_hit_test_and_task_layout_scale_cleanly() {
    use deskkeep::platform::borderless_hit_test;
    use deskkeep::ui::{apply_slim_scroll_style, task_columns};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HTBOTTOM, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    };

    // Hit-test at 1.25x DPI on 560x783 window
    assert_eq!(borderless_hit_test(1, 1, 560, 783, 1.25), HTTOPLEFT as i32);
    assert_eq!(borderless_hit_test(559, 782, 560, 783, 1.25), HTBOTTOMRIGHT as i32);
    assert_eq!(borderless_hit_test(2, 300, 560, 783, 1.25), HTLEFT as i32);
    assert_eq!(borderless_hit_test(558, 300, 560, 783, 1.25), HTRIGHT as i32);
    assert_eq!(borderless_hit_test(200, 2, 560, 783, 1.25), HTTOP as i32);
    assert_eq!(borderless_hit_test(200, 781, 560, 783, 1.25), HTBOTTOM as i32);
    assert_eq!(borderless_hit_test(120, 20, 560, 783, 1.25), HTCAPTION as i32);
    assert_eq!(borderless_hit_test(530, 20, 560, 783, 1.25), HTCLIENT as i32); // Min/Close buttons
    assert_eq!(borderless_hit_test(200, 200, 560, 783, 1.25), HTCLIENT as i32);

    // Right-anchored columns grow when resized wider
    let narrow = task_columns(416.0, true);
    let wide = task_columns(720.0, true);
    assert!(wide.x_pid > narrow.x_pid + 250.0);
    assert!(wide.name_chars > narrow.name_chars + 35);
    assert!(narrow.x_rampct.is_some() && wide.x_rampct.is_some());

    // Virtualized ScrollArea renders only the visible slice and scrolls via mouse wheel
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let scroll_frame = |events: Vec<egui::Event>| -> (usize, usize, f32) {
        let (mut r, mut f, mut oy) = (0usize, 0usize, 0.0_f32);
        run_frame(&ctx, events, |ui| {
            ui.scope(|ui| {
                apply_slim_scroll_style(ui, &p);
                let out = egui::ScrollArea::vertical()
                    .id_salt("test_tasks_scroll")
                    .auto_shrink([false, false])
                    .max_height(200.0)
                    .show_rows(ui, 29.0, 200, |ui, range| {
                        r = range.len();
                        f = range.start;
                        for _ in range {
                            ui.allocate_exact_size(egui::vec2(300.0, 28.0), egui::Sense::hover());
                        }
                    });
                oy = out.state.offset.y;
            });
        });
        (r, f, oy)
    };
    let (rendered, f0, oy0) = scroll_frame(vec![]);
    assert_eq!(f0, 0);
    assert!(oy0 < 0.5);
    let _ = scroll_frame(vec![egui::Event::PointerMoved(egui::pos2(120.0, 80.0))]);
    let _ = scroll_frame(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -290.0),
        modifiers: egui::Modifiers::NONE,
    }]);
    let (_, first_idx, offset_y) = scroll_frame(vec![]);
    assert!(rendered > 0 && rendered < 20, "expected virtualized slice, got {rendered}");
    assert!(offset_y > 100.0 && first_idx > 0, "expected scroll down, got offset={offset_y}, first={first_idx}");
}

#[test]
fn min_window_width_scrollbar_style_and_split_graph_anchoring() {
    use deskkeep::platform::{MIN_WINDOW_H, MIN_WINDOW_W, borderless_hit_test};
    use deskkeep::ui::{apply_slim_scroll_style, task_columns};
    use windows_sys::Win32::UI::WindowsAndMessaging::{HTCAPTION, HTCLIENT, HTRIGHT};

    // Minimum/default window dimensions (568×626)
    assert_eq!(MIN_WINDOW_W, 568.0);
    assert_eq!(MIN_WINDOW_H, 626.0);
    assert_eq!(borderless_hit_test(758, 400, 760, 783, 1.25), HTRIGHT as i32);
    assert_eq!(borderless_hit_test(200, 20, 760, 783, 1.25), HTCAPTION as i32);
    assert_eq!(borderless_hit_test(720, 20, 760, 783, 1.25), HTCLIENT as i32);

    // Column layout reserves space for Kill + floating scrollbar gap
    let default_cols = task_columns(MIN_WINDOW_W - 32.0, false);
    assert!((default_cols.x_ram - (MIN_WINDOW_W - 32.0 - 106.0 - 36.0)).abs() < 0.01);

    // Slim overlay scrollbar configuration
    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 100);
    let mut is_floating = false;
    let mut bar_w = 0.0_f32;
    let mut alloc_w = 99.0_f32;
    run_frame(&ctx, vec![], |ui| {
        apply_slim_scroll_style(ui, &p);
        let s = &ui.style().spacing.scroll;
        is_floating = s.floating;
        bar_w = s.bar_width;
        alloc_w = s.floating_allocated_width;
    });
    assert!(is_floating);
    assert_eq!(bar_w, 5.0);
    assert_eq!(alloc_w, 0.0);

    // Anchoring split CPU/RAM graph to latest sample timestamp keeps normalized x stable
    let mut history = UsageHistory::default();
    history.push(10.0, 12.0, 30.0);
    history.push(11.0, 14.0, 30.5);
    let anchor = history.latest().unwrap().time_secs;
    let p_a = history.normalized_points(anchor);
    let p_b = history.normalized_points(anchor);
    assert_eq!(p_a, p_b);
    assert!((p_a.last().unwrap().0 - 1.0).abs() < 1e-5);
    // Render split side-by-side panels at the new default width
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(MIN_WINDOW_W, MIN_WINDOW_H),
        )),
        ..Default::default()
    };
    let mut graph_w = 0.0_f32;
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let r = usage_graph(ui, &history, anchor, 80.0, &p);
            graph_w = r.rect.width();
        });
    });
    assert!(graph_w >= MIN_WINDOW_W - 24.0);
}

#[test]
fn flat_checkbox_and_tdp_graph_row_expand_height_cleanly() {
    use deskkeep::ui::{TdpGraphMeta, flat_checkbox, usage_graph_with_tdp};

    let ctx = egui::Context::default();
    let p = Palette::resolve(true, BackdropKind::Solid, 95);

    // Checkbox toggles on Space
    let mut checked = false;
    run_frame(&ctx, vec![], |ui| {
        let r = flat_checkbox(ui, &mut checked, &p);
        r.request_focus();
    });
    run_frame(&ctx, vec![key_event(egui::Key::Space, false)], |ui| {
        flat_checkbox(ui, &mut checked, &p);
    });
    assert!(checked);

    // Graph row expands from 80px to 158px (80 + 6 + 72) when TDP monitor is enabled
    let mut history = UsageHistory::default();
    history.push_with_tdp(10.0, 15.0, 32.0, Some(18.0));
    history.push_with_tdp(11.0, 22.0, 33.0, Some(24.5));
    let mut h_off = 0.0_f32;
    let mut h_on = 0.0_f32;
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            h_off = usage_graph_with_tdp(ui, &history, 11.0, 80.0, None, &p).rect.height();
            let meta = TdpGraphMeta {
                source: "CPU+DRAM",
                detail: "CPU 2.5 · RAM 0.3",
                limit_watts: Some(25.0),
                unavailable_reason: None,
            };
            h_on = usage_graph_with_tdp(ui, &history, 11.0, 80.0, Some(meta), &p).rect.height();
        });
    });
    assert!((h_off - 80.0).abs() < 0.5);
    assert!((h_on - 158.0).abs() < 0.5);
}

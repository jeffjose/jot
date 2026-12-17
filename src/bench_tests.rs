//! Quantitative performance benchmark suite for `jot`.
//! Run with:
//!   cargo test --release --bin jot bench_tests -- --ignored --nocapture --test-threads=1

use std::hint::black_box;
use std::time::{Duration, Instant};

use crate::canvas::{Canvas, readable};
use crate::font::{Choice, Fonts, Lcd};
use crate::layout::Rect;
use crate::theme::Theme;
use crate::vt::{self, Cell, Terminal};

/// Realistic 200-column Rust / terminal lines with symbols, parens, hashes, colors, paths.
fn sample_ansi_screen(cols: usize, rows: usize) -> Vec<u8> {
    let templates = [
        "\x1b[38;5;75mpub fn\x1b[0m \x1b[1;33mrender_frame\x1b[0m(canvas: &mut Canvas, rect: Rect, color: u32) -> Result<usize, Error> { // #3E63DD => ok != err\r\n",
        "    \x1b[38;2;142;200;246mlet\x1b[0m alpha = ((src >> 24) & 0xff) as u32; \x1b[38;5;245m// rgb(229, 72, 77) hsl(151 55% 42%) src/app.rs:3650\x1b[0m\r\n",
        "    \x1b[32mfor\x1b[0m (i, cell) \x1b[32min\x1b[0m cells.iter().enumerate() { if cell.bg != dbg && cell.flags & BOLD != 0 { total += 1; } }\r\n",
        "    \x1b[38;5;208mWARNING\x1b[0m [2026-12-09T08:56:11Z] worker-04 processed 12.4 MiB in 14ms (commit a1b2c3d4, https://example.com/docs/v1.2.3)\r\n",
        "    \x1b[3mconst\x1b[0m PATH: &str = \"/home/jeffjose/scripts/jot/src/canvas.rs\"; \x1b[36m/* width >= 1920 && height <= 2160 -> ok */\x1b[0m\r\n",
        "    \x1b[1;31merror[E0382]\x1b[0m: borrow of moved value: `frame` --- src/gpu.rs:187:24 | value used here after move (uuid 550e8400-e29b-41d4-a716-446655440000)\r\n",
    ];
    let mut out = Vec::with_capacity(cols * rows * 2);
    out.extend_from_slice(b"\x1b[2J\x1b[H");
    for r in 0..rows {
        let t = templates[r % templates.len()];
        out.extend_from_slice(t.as_bytes());
        // Pad to ~cols visible characters
        if r % 2 == 0 {
            out.extend_from_slice(b"    // extra_padding_field != other && value == 42 -> done\r\n");
        }
    }
    out
}

fn default_choice(lcd: Option<Lcd>) -> Choice {
    Choice {
        family: crate::font::TERMINAL_DEFAULT.into(),
        size: 13.0,
        ui_family: crate::font::INTERFACE_DEFAULT.into(),
        ui_size: 13.0,
        ligatures: true,
        bold: true,
        lcd,
        line_height: 1.25,
    }
}

fn measure_median<F: FnMut()>(warmup: usize, iters: usize, mut f: F) -> Duration {
    for _ in 0..warmup {
        f();
    }
    let mut times = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        f();
        times.push(t0.elapsed());
    }
    times.sort();
    times[times.len() / 2]
}

#[test]
#[ignore]
fn bench_all() {
    println!("\n==================== JOT PERFORMANCE BENCHMARK ====================");

    // 1. Cold Fonts::new on a fresh thread (clean thread_local caches)
    let cold_fonts_us = {
        let mut times = Vec::new();
        for _ in 0..5 {
            let d = std::thread::spawn(|| {
                let choice = default_choice(Some(Lcd::Rgb));
                let t0 = Instant::now();
                let f = Fonts::new(&choice, 1.0);
                let dt = t0.elapsed();
                black_box(f.cell_w);
                dt
            })
            .join()
            .unwrap();
            times.push(d);
        }
        times.sort();
        times[times.len() / 2].as_secs_f64() * 1000.0
    };
    println!("STARTUP  fonts_new_cold (fresh thread):       {:8.3} ms", cold_fonts_us);

    // 1b. Bold=false default Fonts::new on a fresh thread
    let cold_fonts_nobold_ms = {
        let mut times = Vec::new();
        for _ in 0..5 {
            let d = std::thread::spawn(|| {
                let mut choice = default_choice(Some(Lcd::Rgb));
                choice.bold = false;
                let t0 = Instant::now();
                let f = Fonts::new(&choice, 1.0);
                let dt = t0.elapsed();
                black_box(f.cell_w);
                dt
            })
            .join()
            .unwrap();
            times.push(d);
        }
        times.sort();
        times[times.len() / 2].as_secs_f64() * 1000.0
    };
    println!("STARTUP  fonts_new_cold (bold=false default): {:8.3} ms", cold_fonts_nobold_ms);

    // 2. color_spans on 60 rows of realistic code
    let rows_chars: Vec<Vec<char>> = {
        let templates = [
            "pub fn render_frame(canvas: &mut Canvas, rect: Rect, color: u32) -> Result<usize, Error> { // #3E63DD => ok != err (foo bar baz qux) }",
            "    let alpha = ((src >> 24) & 0xff) as u32; // rgb(229, 72, 77) hsl(151 55% 42%) src/app.rs:3650 value_a(x, y) + value_b(z)",
            "    for (i, cell) in cells.iter().enumerate() { if cell.bg != dbg && cell.flags & BOLD != 0 { total += 1; } } // normal comment no colors",
            "    WARNING [2026-12-09T08:56:11Z] worker-04 processed 12.4 MiB in 14ms (commit a1b2c3d4, https://example.com/docs/v1.2.3) fn_call(1, 2)",
            "    const PATH: &str = \"/home/jeffjose/scripts/jot/src/canvas.rs\"; /* width >= 1920 && height <= 2160 -> ok */ some_fn(a, b, c)",
            "    error[E0382]: borrow of moved value: `frame` --- src/gpu.rs:187:24 | value used here after move (uuid 550e8400-e29b-41d4-a716-446655440000)",
        ];
        (0..60)
            .map(|r| {
                let mut v: Vec<char> = templates[r % templates.len()].chars().collect();
                v.resize(200, ' ');
                v
            })
            .collect()
    };
    let color_spans_ms = measure_median(3, 15, || {
        let mut count = 0usize;
        for row in &rows_chars {
            let s = crate::app::links::color_spans(row);
            count += s.len();
        }
        black_box(count);
    })
    .as_secs_f64()
        * 1000.0;
    println!("FRAME    color_spans (60x200 code rows):      {:8.3} ms", color_spans_ms);

    // 3. Ligature shaping (cold & warm) on 60x200 rows
    let shape_cold_ms = {
        let mut times = Vec::new();
        let mut run_buf = String::with_capacity(200);
        for _ in 0..5 {
            let mut fonts = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
            let t0 = Instant::now();
            let mut hits = 0usize;
            for row in &rows_chars {
                fonts.shape_chars_row(row, false, &mut run_buf, |_, _| hits += 1);
            }
            black_box(hits);
            times.push(t0.elapsed());
        }
        times.sort();
        times[times.len() / 2].as_secs_f64() * 1000.0
    };
    println!("FRAME    ligature_shape_cold (60x200 rows):   {:8.3} ms", shape_cold_ms);

    let mut fonts_warm = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
    let mut run_buf_warm = String::with_capacity(200);
    let shape_warm_ms = measure_median(5, 30, || {
        let mut hits = 0usize;
        for row in &rows_chars {
            fonts_warm.shape_chars_row(row, false, &mut run_buf_warm, |_, _| hits += 1);
        }
        black_box(hits);
    })
    .as_secs_f64()
        * 1000.0;
    println!("FRAME    ligature_shape_warm (60x200 rows):   {:8.3} ms", shape_warm_ms);

    // 4. VT write throughput (16 MB ANSI) + VT rows extraction (200x60)
    let theme = Theme::by_name("dark");
    let mut term = Terminal::new(200, 60, 10_000, theme, Box::new(|_| {}));
    let screen_bytes = sample_ansi_screen(200, 60);
    let big_chunk = {
        let mut v = Vec::with_capacity(16 * 1024 * 1024);
        while v.len() < 16 * 1024 * 1024 {
            v.extend_from_slice(&screen_bytes);
        }
        v
    };
    let vt_write_t0 = Instant::now();
    for chunk in big_chunk.chunks(64 * 1024) {
        term.write(chunk);
    }
    let vt_write_dt = vt_write_t0.elapsed();
    let vt_mb_s = (big_chunk.len() as f64 / (1024.0 * 1024.0)) / vt_write_dt.as_secs_f64();
    println!("VT       write_throughput (16 MB ANSI):       {:8.1} MB/s ({:.2} ms)", vt_mb_s, vt_write_dt.as_secs_f64() * 1000.0);

    term.write(&screen_bytes);
    let mut row_buf: Vec<Cell> = Vec::new();
    let vt_rows_ms = measure_median(5, 50, || {
        term.update();
        let mut total_cells = 0usize;
        term.rows(true, &[], &mut row_buf, |_y, cells, _| {
            total_cells += cells.len();
        });
        black_box(total_cells);
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       rows_extract (200x60 = 12k cells):   {:8.3} ms", vt_rows_ms);

    // 5. Canvas pixel rendering: glyph blit (LCD + Gray), fill, UI text, round_fill/panel
    let mut fonts_lcd = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
    let mut fonts_gray = Fonts::new(&default_choice(None), 1.0);
    let (cw, ch) = (fonts_lcd.cell_w, fonts_lcd.cell_h);
    let win_w = (200 * cw).max(1920);
    let win_h = (60 * ch).max(1080);
    let mut canvas = Canvas::new();
    canvas.resize(win_w, win_h);
    let full_rect = Rect { x: 0, y: 0, w: win_w, h: win_h };

    // Warm glyph caches
    for row in &rows_chars {
        for &c in row {
            if c != ' ' {
                let _ = fonts_lcd.glyph(c, 0);
                let _ = fonts_gray.glyph(c, 0);
            }
        }
    }

    let blit_lcd_ms = measure_median(5, 30, || {
        canvas.fill(full_rect, 0x161618);
        for (y, row) in rows_chars.iter().enumerate() {
            let top = y as i32 * ch;
            let clip = Rect { x: 0, y: top, w: win_w, h: ch };
            for (x, &c) in row.iter().enumerate() {
                if c != ' ' {
                    let g = fonts_lcd.glyph(c, 0);
                    canvas.glyph(g, x as i32 * cw, top, 0xE6E6E8, clip);
                }
            }
        }
        black_box(canvas.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   full_screen_blit_lcd (200x60):       {:8.3} ms", blit_lcd_ms);

    let blit_gray_ms = measure_median(5, 30, || {
        canvas.fill(full_rect, 0x161618);
        for (y, row) in rows_chars.iter().enumerate() {
            let top = y as i32 * ch;
            let clip = Rect { x: 0, y: top, w: win_w, h: ch };
            for (x, &c) in row.iter().enumerate() {
                if c != ' ' {
                    let g = fonts_gray.glyph(c, 0);
                    canvas.glyph(g, x as i32 * cw, top, 0xE6E6E8, clip);
                }
            }
        }
        black_box(canvas.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   full_screen_blit_gray (200x60):      {:8.3} ms", blit_gray_ms);

    let ui_text_ms = measure_median(5, 30, || {
        let clip = full_rect;
        for i in 0..100 {
            canvas.text(&mut fonts_lcd.ui, "woodwind: ~/scripts/jot — cargo test --release", 20.0, (i * 10) % (win_h - 30), 0xE6E6E8, clip);
        }
        black_box(canvas.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   ui_text (100 labels, LCD):           {:8.3} ms", ui_text_ms);

    let panel_ms = measure_median(5, 30, || {
        canvas.panel(Rect { x: 200, y: 150, w: 600, h: 420 }, 10, 0x222226, 0x3A3A40);
        black_box(canvas.pixels[200]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   panel_with_shadow (600x420):         {:8.3} ms", panel_ms);

    // 6. Full simulated draw_pane pipeline (200x60, warm caches, all features on)
    use crate::font::LIG_SYM;
    let mut chars_b: Vec<char> = Vec::with_capacity(200);
    let mut ligs_b: Vec<u16> = Vec::with_capacity(200);
    let mut run_b: String = String::with_capacity(200);
    let full_frame_ms = measure_median(5, 25, || {
        term.update();
        let (dfg, dbg) = term.colors();
        canvas.fill(full_rect, dbg);
        term.rows(true, &[], &mut row_buf, |y, cells, _| {
            let top = y as i32 * ch;
            let line = Rect { x: 0, y: top, w: win_w, h: ch };
            let mut row_uniform_bg = true;
            let mut has_color_trigger = false;
            let mut active_len = 0usize;
            let mut run_bg = dbg;
            let mut run_x0 = 0i32;
            let mut run_w = 0i32;
            for (x, c) in cells.iter().enumerate() {
                if c.ch == '#' || c.ch == '(' {
                    has_color_trigger = true;
                }
                if c.ch != '\0' && c.ch != ' ' {
                    active_len = x + 1;
                }
                let bg = c.bg.unwrap_or(dbg);
                let cx = x as i32 * cw;
                if bg != dbg {
                    row_uniform_bg = false;
                    if bg == run_bg && run_w > 0 && cx == run_x0 + run_w {
                        run_w += cw;
                    } else {
                        if run_w > 0 {
                            canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
                        }
                        run_bg = bg;
                        run_x0 = cx;
                        run_w = cw;
                    }
                } else if run_w > 0 {
                    canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
                    run_w = 0;
                }
            }
            if run_w > 0 {
                canvas.fill(Rect { x: run_x0, y: top, w: run_w, h: ch }, run_bg);
            }
            if has_color_trigger {
                chars_b.clear();
                chars_b.extend(cells[..active_len].iter().map(|c| if c.ch == '\0' { ' ' } else { c.ch }));
                let spans = crate::app::links::color_spans(&chars_b);
                black_box(spans.len());
            }
            ligs_b.clear();
            let mut any_lig = false;
            let mut i = 0;
            while i < active_len {
                if !cells[i].ch.is_ascii_graphic() {
                    i += 1;
                    continue;
                }
                let bold = cells[i].flags & vt::BOLD != 0;
                let mut j = i;
                let mut has_sym = false;
                let mut prev_w = false;
                while j < active_len && cells[j].ch.is_ascii_graphic() && (cells[j].flags & vt::BOLD != 0) == bold {
                    let b = cells[j].ch as u8;
                    if LIG_SYM[b as usize] {
                        has_sym = true;
                    } else if b == b'w' {
                        if prev_w {
                            has_sym = true;
                        }
                        prev_w = true;
                    } else {
                        prev_w = false;
                    }
                    j += 1;
                }
                if j - i >= 2 && has_sym {
                    run_b.clear();
                    for c in &cells[i..j] {
                        run_b.push(c.ch);
                    }
                    if let Some(diffs) = fonts_lcd.shape(&run_b, bold) {
                        if !any_lig {
                            ligs_b.resize(active_len, 0);
                            any_lig = true;
                        }
                        for &(k, id) in diffs {
                            ligs_b[i + k as usize] = id;
                        }
                    }
                }
                i = j;
            }
            let font_gen = fonts_lcd.cache_gen;
            let mut last_pair = (u32::MAX, u32::MAX, 0u32);
            let mut prev_right = i32::MIN;
            for (x, c) in cells[..active_len].iter().enumerate() {
                if c.ch == '\0' || c.ch == ' ' {
                    continue;
                }
                let (raw_fg, bg) = (c.fg.unwrap_or(dfg), c.bg.unwrap_or(dbg));
                let fg = if last_pair.0 == raw_fg && last_pair.1 == bg {
                    last_pair.2
                } else {
                    let r = readable(raw_fg, bg, 4.5);
                    last_pair = (raw_fg, bg, r);
                    r
                };
                let style = (c.flags & vt::BOLD != 0) as u8 | (((c.flags & vt::ITALIC != 0) as u8) << 1);
                let lig_id = if any_lig { ligs_b[x] } else { 0 };
                let g = if lig_id != 0 { fonts_lcd.glyph_id(lig_id, style) } else { fonts_lcd.glyph(c.ch, style) };
                let left = x as i32 * cw;
                let gx = left + g.left;
                let fits_vert = g.top >= 0 && g.top + g.height as i32 <= ch;
                let bg_clean = row_uniform_bg || (g.left >= 0 && g.left + g.width as i32 <= cw);
                if fits_vert && bg_clean && gx >= prev_right && g.color.is_none() {
                    canvas.glyph_solid(g, left, top, fg, bg, font_gen, line);
                } else {
                    canvas.glyph(g, left, top, fg, line);
                }
                if g.width > 0 {
                    prev_right = prev_right.max(gx + g.width as i32);
                }
            }
        });
        black_box(canvas.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("FRAME    full_draw_pane_200x60 (all features): {:7.3} ms ({:.1} FPS)", full_frame_ms, 1000.0 / full_frame_ms);

    // 7. Single-row update (typing one char)
    let single_row_ms = measure_median(10, 100, || {
        term.write(b"x");
        term.update();
        let (dfg, dbg) = term.colors();
        term.rows(false, &[], &mut row_buf, |y, cells, _| {
            let top = y as i32 * ch;
            let line = Rect { x: 0, y: top, w: win_w, h: ch };
            canvas.fill(line, dbg);
            for (x, c) in cells.iter().enumerate() {
                let (fg, bg) = (c.fg.unwrap_or(dfg), c.bg.unwrap_or(dbg));
                let fg = readable(fg, bg, 4.5);
                if c.ch != '\0' && c.ch != ' ' {
                    let style = (c.flags & vt::BOLD != 0) as u8;
                    let g = fonts_lcd.glyph(c.ch, style);
                    canvas.glyph(g, x as i32 * cw, top, fg, line);
                }
            }
        });
        black_box(canvas.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("FRAME    single_row_update:                   {:8.3} ms", single_row_ms);

    // 7b. 4K HiDPI (scale=2.0, ~3840x2160, 200x60) full-screen blit LCD
    let mut fonts_4k = Fonts::new(&default_choice(Some(Lcd::Rgb)), 2.0);
    let (cw4, ch4) = (fonts_4k.cell_w, fonts_4k.cell_h);
    let w4k = (200 * cw4).max(3840);
    let h4k = (60 * ch4).max(2160);
    let mut canvas_4k = Canvas::new();
    canvas_4k.resize(w4k, h4k);
    let rect_4k = Rect { x: 0, y: 0, w: w4k, h: h4k };
    for row in &rows_chars {
        for &c in row {
            if c != ' ' {
                let _ = fonts_4k.glyph(c, 0);
            }
        }
    }
    let blit_4k_ms = measure_median(3, 15, || {
        canvas_4k.fill(rect_4k, 0x161618);
        for (y, row) in rows_chars.iter().enumerate() {
            let top = y as i32 * ch4;
            let clip = Rect { x: 0, y: top, w: w4k, h: ch4 };
            for (x, &c) in row.iter().enumerate() {
                if c != ' ' {
                    let g = fonts_4k.glyph(c, 0);
                    canvas_4k.glyph(g, x as i32 * cw4, top, 0xE6E6E8, clip);
                }
            }
        }
        black_box(canvas_4k.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   4k_hidpi_blit_lcd (200x60 @2x):      {:8.3} ms ({:.1} FPS)", blit_4k_ms, 1000.0 / blit_4k_ms);

    // 7c. screen_row (called by prompt_read every frame when at prompt)
    let mut srow_buf: Vec<Cell> = Vec::new();
    let srow_ms = measure_median(10, 200, || {
        term.screen_row(0, 200, &mut srow_buf);
        black_box(srow_buf.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       screen_row (200 cols):               {:8.3} ms", srow_ms);

    // 8. Real mux server + PTY bandwidth & keystroke roundtrip latency
    bench_mux_e2e();

    println!("===================================================================\n");
}

fn bench_mux_e2e() {
    use std::sync::{Arc, Mutex};
    use std::sync::mpsc::channel;

    // Isolated XDG_RUNTIME_DIR and XDG_STATE_HOME so we never touch the user's real session
    let dir = std::env::temp_dir().join(format!("jot-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("jot")).unwrap();
    std::fs::create_dir_all(dir.join("state")).unwrap();

    let prev_rt = std::env::var_os("XDG_RUNTIME_DIR");
    let prev_st = std::env::var_os("XDG_STATE_HOME");
    std::env::set_var("XDG_RUNTIME_DIR", &dir);
    std::env::set_var("XDG_STATE_HOME", dir.join("state"));

    let sock = crate::mux::socket();
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    let sock_srv = sock.clone();
    std::thread::spawn(move || {
        crate::mux::server::run(&sock_srv, None, false, false);
    });
    for _ in 0..500 {
        if sock.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    let (out_tx, out_rx) = channel::<(u64, Vec<u8>)>();
    let tx_wrap = Arc::new(Mutex::new(out_tx));

    let t_connect = Instant::now();
    let tx2 = tx_wrap.clone();
    let attached = crate::mux::Client::open(move |h| {
        if let crate::mux::Heard::Output(pane, bytes) = h {
            let _ = tx2.lock().unwrap().send((pane, bytes));
        }
    })
    .expect("mux client open");
    let connect_ms = t_connect.elapsed().as_secs_f64() * 1000.0;
    println!("STARTUP  mux_client_connect + hello:          {:8.3} ms", connect_ms);

    let client = attached.client;

    // Keystroke roundtrip latency via `stty raw -echo; cat`? Actually `cat` with default PTY echo
    // echoes every byte immediately inside the kernel line discipline -> PTY master -> server -> socket -> client!
    let (pane, _pid) = client.spawn("stty -echo; exec cat", &dir, 200, 60, (1600, 960), "").expect("spawn cat");
    // Wait for cat to start by sending a probe byte
    std::thread::sleep(Duration::from_millis(80));
    while out_rx.try_recv().is_ok() {}
    client.input(pane, b"Z\n");
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok((p, b)) = out_rx.recv_timeout(Duration::from_millis(50)) {
            if p == pane && b.contains(&b'Z') {
                break;
            }
        }
    }
    while out_rx.try_recv().is_ok() {}

    // Warm up 20 keystrokes (stabilize CPU freq / thread wakeup) then measure 200 roundtrips
    let mut term = Terminal::new(200, 60, 10_000, Theme::by_name("dark"), Box::new(|_| {}));
    for i in 0..20u8 {
        let ch = b'a' + (i % 26);
        client.input(pane, &[ch, b'\n']);
        loop {
            let (p, b) = out_rx.recv_timeout(Duration::from_secs(2)).expect("warmup echo");
            if p == pane {
                term.write(&b);
                if b.contains(&ch) {
                    break;
                }
            }
        }
    }
    let mut rtts = Vec::with_capacity(200);
    for i in 0..200u8 {
        let ch = b'a' + (i % 26);
        let msg = [ch, b'\n'];
        let t0 = Instant::now();
        client.input(pane, &msg);
        loop {
            let (p, b) = out_rx.recv_timeout(Duration::from_secs(2)).expect("echo");
            if p == pane {
                term.write(&b);
                if b.contains(&ch) {
                    rtts.push(t0.elapsed());
                    break;
                }
            }
        }
    }
    rtts.sort();
    let p50_us = rtts[rtts.len() / 2].as_secs_f64() * 1e6;
    let p99_us = rtts[(rtts.len() * 99) / 100].as_secs_f64() * 1e6;
    println!("LATENCY  keystroke_e2e_roundtrip (p50 / p99): {:6.1} / {:6.1} us", p50_us, p99_us);
    client.close(pane);

    // Bandwidth benchmark: blast 32 MB of realistic ANSI lines through PTY -> mux server -> socket -> client -> vt.write
    let payload_path = dir.join("payload.bin");
    let line = b"\x1b[32m2026-12-09\x1b[0m \x1b[1;34mINFO\x1b[0m pub fn render_row(x: usize) -> Result<(), Err> { total += 1; } #3E63DD\n";
    let target_bytes = 32 * 1024 * 1024;
    let mut payload = Vec::with_capacity(target_bytes + 1024);
    while payload.len() < target_bytes {
        payload.extend_from_slice(line);
    }
    payload.extend_from_slice(b"___JOT_BENCH_END___\n");
    std::fs::write(&payload_path, &payload).unwrap();

    while out_rx.try_recv().is_ok() {}
    let cmd = format!("cat {}; exit 0", payload_path.display());
    let (bpane, _bpid) = client.spawn(&cmd, &dir, 200, 60, (1600, 960), "").expect("spawn cat payload");
    let mut bterm = Terminal::new(200, 60, 10_000, Theme::by_name("dark"), Box::new(|_| {}));
    let mut got_bytes = 0usize;
    let mut t_first: Option<Instant> = None;
    let mut chunks = 0usize;
    loop {
        let (p, b) = out_rx.recv_timeout(Duration::from_secs(30)).expect("bandwidth chunk");
        if p != bpane {
            continue;
        }
        if t_first.is_none() {
            t_first = Some(Instant::now());
        }
        chunks += 1;
        got_bytes += b.len();
        bterm.write(&b);
        if b.windows(19).any(|w| w == b"___JOT_BENCH_END___") || got_bytes >= payload.len() {
            break;
        }
    }
    let dt = t_first.unwrap().elapsed();
    let mb_s = (got_bytes as f64 / (1024.0 * 1024.0)) / dt.as_secs_f64();
    println!("BANDWDTH pty->mux->client->vt (32 MB cooked): {:8.1} MB/s ({:.1} ms, {} chunks)", mb_s, dt.as_secs_f64() * 1000.0, chunks);
    client.close(bpane);

    // Raw (-opost) bandwidth benchmark (e.g. TUI/nvim/ssh/kitty-graphics, removes kernel OPOST cap)
    while out_rx.try_recv().is_ok() {}
    let cmd_raw = format!("stty -opost; cat {}; exit 0", payload_path.display());
    let (rpane, _rpid) = client.spawn(&cmd_raw, &dir, 200, 60, (1600, 960), "").expect("spawn raw cat");
    let mut rterm = Terminal::new(200, 60, 10_000, Theme::by_name("dark"), Box::new(|_| {}));
    let mut rgot = 0usize;
    let mut rt_first: Option<Instant> = None;
    let mut rchunks = 0usize;
    loop {
        let (p, b) = out_rx.recv_timeout(Duration::from_secs(30)).expect("raw bandwidth chunk");
        if p != rpane {
            continue;
        }
        if rt_first.is_none() {
            rt_first = Some(Instant::now());
        }
        rchunks += 1;
        rgot += b.len();
        rterm.write(&b);
        if b.windows(19).any(|w| w == b"___JOT_BENCH_END___") || rgot >= payload.len() {
            break;
        }
    }
    let rdt = rt_first.unwrap().elapsed();
    let rmb_s = (rgot as f64 / (1024.0 * 1024.0)) / rdt.as_secs_f64();
    println!("BANDWDTH pty->mux->client->vt (32 MB raw):    {:8.1} MB/s ({:.1} ms, {} chunks)", rmb_s, rdt.as_secs_f64() * 1000.0, rchunks);
    client.close(rpane);

    // Clean up
    drop(client);
    if let Some(v) = prev_rt {
        std::env::set_var("XDG_RUNTIME_DIR", v);
    } else {
        std::env::remove_var("XDG_RUNTIME_DIR");
    }
    if let Some(v) = prev_st {
        std::env::set_var("XDG_STATE_HOME", v);
    } else {
        std::env::remove_var("XDG_STATE_HOME");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn bench_round2() {
    println!("\n==================== JOT ROUND 2 BENCHMARK ====================");

    // 1. VT rows_extract (styled 200x60) & plain unstyled 200x60
    let theme = Theme::by_name("dark");
    let mut term = Terminal::new(200, 60, 10_000, theme, Box::new(|_| {}));
    let screen_bytes = sample_ansi_screen(200, 60);
    term.write(&screen_bytes);
    let mut row_buf: Vec<Cell> = Vec::new();
    let vt_styled_ms = measure_median(5, 50, || {
        term.update();
        let mut total = 0usize;
        term.rows(true, &[], &mut row_buf, |_y, cells, _| {
            total += cells.len();
        });
        black_box(total);
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       rows_extract_styled (200x60):        {:8.3} ms", vt_styled_ms);

    let mut term_plain = Terminal::new(200, 60, 10_000, theme, Box::new(|_| {}));
    let mut plain_screen = Vec::new();
    plain_screen.extend_from_slice(b"\x1b[2J\x1b[H");
    for r in 0..60 {
        plain_screen.extend_from_slice(format!("line {r:04}: the quick brown fox jumps over the lazy dog 0123456789 abcdefghijklmnopqrstuvwxyz\r\n").as_bytes());
    }
    term_plain.write(&plain_screen);
    let vt_plain_ms = measure_median(5, 50, || {
        term_plain.update();
        let mut total = 0usize;
        term_plain.rows(true, &[], &mut row_buf, |_y, cells, _| {
            total += cells.len();
        });
        black_box(total);
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       rows_extract_plain (200x60):         {:8.3} ms", vt_plain_ms);

    // 2. prompt_read (screen_row vs screen_row_chars on 200 cols)
    let mut srow_buf: Vec<Cell> = Vec::new();
    let srow_ms = measure_median(10, 200, || {
        term.screen_row(0, 200, &mut srow_buf);
        black_box(srow_buf.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       screen_row_full (200 cols):          {:8.3} ms", srow_ms);
    let mut schar_buf: Vec<char> = Vec::new();
    let schar_ms = measure_median(10, 200, || {
        term.screen_row_chars(0, 200, &mut schar_buf);
        black_box(schar_buf.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       screen_row_chars (200 cols):         {:8.3} ms", schar_ms);

    // 2b. Scroll-by-1 & scroll-by-3 frame render (200x60 @1x and @4K HiDPI 2x): full redraw vs scroll-blit
    {
        for (label, scale) in [("1x", 1.0f32), ("4k_2x", 2.0f32)] {
            let mut f = Fonts::new(&default_choice(Some(Lcd::Rgb)), scale);
            let (cw, ch) = (f.cell_w, f.cell_h);
            let ww = (200 * cw).max((1920.0 * scale) as i32);
            let hh = (60 * ch).max((1080.0 * scale) as i32);
            let mut cv = Canvas::new();
            cv.resize(ww, hh);
            let pane_rect = Rect { x: 0, y: 0, w: ww, h: 60 * ch };
            let mut sterm = Terminal::new(200, 60, 10_000, theme, Box::new(|_| {}));
            sterm.write(&screen_bytes);
            // Warm glyph cache
            let mut rbuf = Vec::new();
            sterm.update();
            sterm.rows(true, &[], &mut rbuf, |_, cells, _| {
                for c in cells {
                    if c.ch != '\0' && c.ch != ' ' {
                        let style = (c.flags & vt::BOLD != 0) as u8 | (((c.flags & vt::ITALIC != 0) as u8) << 1);
                        let _ = f.glyph(c.ch, style);
                    }
                }
            });
            let scroll_line = b"\x1b[38;5;75mpub fn\x1b[0m \x1b[1;33mscroll_step\x1b[0m(x: usize) -> Result<usize, Err> { total += 1; } // #3E63DD => ok != err\r\n";

            // Baseline: full-pane redraw on 1-line scroll (no scroll-blit)
            let full_1_ms = measure_median(3, 20, || {
                sterm.write(scroll_line);
                sterm.update();
                let (dfg, dbg) = sterm.colors();
                cv.fill(pane_rect, dbg);
                sterm.rows(true, &[], &mut rbuf, |y, cells, _| {
                    let top = y as i32 * ch;
                    let line = Rect { x: 0, y: top, w: ww, h: ch };
                    let mut last_pair = (u32::MAX, u32::MAX, 0u32);
                    for (x, c) in cells.iter().enumerate() {
                        if c.ch == '\0' || c.ch == ' ' { continue; }
                        let (rfg, bg) = (c.fg.unwrap_or(dfg), c.bg.unwrap_or(dbg));
                        let fg = if last_pair.0 == rfg && last_pair.1 == bg { last_pair.2 } else { let r = readable(rfg, bg, 4.5); last_pair = (rfg, bg, r); r };
                        let style = (c.flags & vt::BOLD != 0) as u8 | (((c.flags & vt::ITALIC != 0) as u8) << 1);
                        let g = f.glyph(c.ch, style);
                        cv.glyph(g, x as i32 * cw, top, fg, line);
                    }
                });
                black_box(cv.pixels[0]);
            })
            .as_secs_f64() * 1000.0;

            // Optimized: Row-ID scroll-blit on 1-line scroll
            let mut scache = vt::ScrollCache::default();
            let d0 = sterm.update();
            sterm.rows_smart(true, true, d0, &[], &mut scache, &mut rbuf, |_, _| {});
            let mut uploaded_px_smart = 0i64;
            let smart_1_ms = measure_median(3, 20, || {
                sterm.write(scroll_line);
                let dirty = sterm.update();
                let (dfg, dbg) = sterm.colors();
                let mut dmg_px = 0i64;
                sterm.rows_smart(false, true, dirty, &[], &mut scache, &mut rbuf, |ev, _| match ev {
                    vt::RowEvent::Scroll(delta) => {
                        cv.scroll_rect(pane_rect, -(delta as i32) * ch);
                    }
                    vt::RowEvent::Row { y, cells, .. } => {
                        let top = y as i32 * ch;
                        let line = Rect { x: 0, y: top, w: ww, h: ch };
                        cv.fill(line, dbg);
                        dmg_px += line.w as i64 * line.h as i64;
                        let mut last_pair = (u32::MAX, u32::MAX, 0u32);
                        for (x, c) in cells.iter().enumerate() {
                            if c.ch == '\0' || c.ch == ' ' { continue; }
                            let (rfg, bg) = (c.fg.unwrap_or(dfg), c.bg.unwrap_or(dbg));
                            let fg = if last_pair.0 == rfg && last_pair.1 == bg { last_pair.2 } else { let r = readable(rfg, bg, 4.5); last_pair = (rfg, bg, r); r };
                            let style = (c.flags & vt::BOLD != 0) as u8 | (((c.flags & vt::ITALIC != 0) as u8) << 1);
                            let g = f.glyph(c.ch, style);
                            cv.glyph(g, x as i32 * cw, top, fg, line);
                        }
                    }
                });
                uploaded_px_smart = dmg_px;
                black_box(cv.pixels[0]);
            })
            .as_secs_f64() * 1000.0;

            // Optimized GPU-path: VRAM scroll-copy (no 33 MB CPU memmove) + only new rows rendered
            let mut scache_gpu = vt::ScrollCache::default();
            let d1 = sterm.update();
            sterm.rows_smart(true, true, d1, &[], &mut scache_gpu, &mut rbuf, |_, _| {});
            let gpu_smart_1_ms = measure_median(3, 20, || {
                sterm.write(scroll_line);
                let dirty = sterm.update();
                let (dfg, dbg) = sterm.colors();
                sterm.rows_smart(false, true, dirty, &[], &mut scache_gpu, &mut rbuf, |ev, _| match ev {
                    vt::RowEvent::Scroll(delta) => {
                        black_box(delta);
                    }
                    vt::RowEvent::Row { y, cells, .. } => {
                        let top = y as i32 * ch;
                        let line = Rect { x: 0, y: top, w: ww, h: ch };
                        cv.fill(line, dbg);
                        let mut last_pair = (u32::MAX, u32::MAX, 0u32);
                        for (x, c) in cells.iter().enumerate() {
                            if c.ch == '\0' || c.ch == ' ' { continue; }
                            let (rfg, bg) = (c.fg.unwrap_or(dfg), c.bg.unwrap_or(dbg));
                            let fg = if last_pair.0 == rfg && last_pair.1 == bg { last_pair.2 } else { let r = readable(rfg, bg, 4.5); last_pair = (rfg, bg, r); r };
                            let style = (c.flags & vt::BOLD != 0) as u8 | (((c.flags & vt::ITALIC != 0) as u8) << 1);
                            let g = f.glyph(c.ch, style);
                            cv.glyph(g, x as i32 * cw, top, fg, line);
                        }
                    }
                });
                black_box(cv.pixels[0]);
            })
            .as_secs_f64() * 1000.0;

            let full_px = pane_rect.w as i64 * pane_rect.h as i64;
            println!(
                "SCROLL   pane_scroll_1line_{label:<5} CPU: {:6.3} -> {:6.3} ms ({:4.2}x) | GPU-VRAM: {:6.3} ms ({:5.1}x) | upload: {} -> {} kpx ({:.1}x)",
                full_1_ms,
                smart_1_ms,
                full_1_ms / smart_1_ms,
                gpu_smart_1_ms,
                full_1_ms / gpu_smart_1_ms,
                full_px / 1000,
                uploaded_px_smart / 1000,
                full_px as f64 / uploaded_px_smart.max(1) as f64
            );
        }
    }

    // 3. @ fuzzy search: promptchips::deep_offers over 20,000 realistic project paths
    let below_20k: Vec<(String, bool)> = {
        let dirs = ["src/app", "src/mux", "vendor/ghostty/src/terminal", "tests/integration", "assets/themes", "crates/core/src/render", "docs/design/notes", "scripts/bench"];
        let files = ["main.rs", "canvas.rs", "font.rs", "promptchips.rs", "sidebar.rs", "finder.rs", "render.zig", "page.zig", "server.rs", "config.toml", "session.rs", "links.rs"];
        (0..20_000)
            .map(|i| {
                let d = dirs[i % dirs.len()];
                let sub = i / (dirs.len() * files.len());
                let f = files[(i / dirs.len()) % files.len()];
                (format!("{d}/mod_{sub}/{f}"), i % 17 == 0)
            })
            .collect()
    };
    let deep_ms = measure_median(2, 10, || {
        let out = crate::app::promptchips::deep_offers("prch", &below_20k);
        black_box(out.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("SEARCH   promptchips_deep_offers (20k paths): {:8.3} ms", deep_ms);

    // 4. Ctrl+K output search: count_in + find_in across 25,000 scrollback lines
    let sb_lines: Vec<String> = (0..25_000)
        .map(|i| {
            if i % 137 == 0 {
                format!("2026-12-09T09:12:{:02}Z ERROR [worker-{i}] failed to connect to upstream Socket timeout after 3000ms", i % 60)
            } else {
                format!("2026-12-09T09:12:{:02}Z INFO  [worker-{i}] processed request /api/v2/items/{i} in 1.4ms status=200 ok", i % 60)
            }
        })
        .collect();
    let finder_ms = measure_median(2, 10, || {
        let mut hits = 0usize;
        for line in &sb_lines {
            let n = crate::app::finder::count_in(line, "socket");
            if n > 0 {
                let lit = crate::app::finder::find_in(line, "socket");
                black_box(lit);
                hits += n;
            }
        }
        black_box(hits);
    })
    .as_secs_f64()
        * 1000.0;
    println!("SEARCH   finder_output_search (25k lines):    {:8.3} ms", finder_ms);

    // 5. palette::score over 500 items x 20 queries
    let pal_items: Vec<String> = (0..500).map(|i| format!("Workspace Project #{i} — Split Right Terminal Command")).collect();
    let pal_ms = measure_median(3, 20, || {
        let mut sum = 0i64;
        for item in &pal_items {
            if let Some(s) = crate::palette::score(item, "split term", true) {
                sum += s as i64;
            }
        }
        black_box(sum);
    })
    .as_secs_f64()
        * 1000.0;
    println!("SEARCH   palette_score (500 items):           {:8.3} ms", pal_ms);

    // 6. watch::Filter::pass on 4 MB burst (~40,000 ANSI lines)
    let filter_burst: Vec<u8> = {
        let mut v = Vec::with_capacity(4 * 1024 * 1024);
        for i in 0..40_000 {
            if i % 50 == 0 {
                v.extend_from_slice(format!("\x1b[31mERROR\x1b[0m line {i}: connection refused to database shard {i}\n").as_bytes());
            } else {
                v.extend_from_slice(format!("\x1b[32mINFO\x1b[0m  line {i}: normal heartbeat ok latency=0.4ms seq={i}\n").as_bytes());
            }
        }
        v
    };
    let filter_ms = measure_median(1, 5, || {
        let mut f = crate::app::watch::Filter::new_active("error");
        let (out, _) = f.pass(&filter_burst);
        black_box(out.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("WATCH    filter_pass (40k lines / ~3 MB):     {:8.3} ms", filter_ms);

    // 7. Editor syntax::tokens on 20-line complex shell command
    let ed_lines: Vec<Vec<char>> = [
        "FOO=bar BAZ=123 cargo test --release --manifest-path ~/scripts/jot/Cargo.toml -- --nocapture \\",
        "  | grep -E 'bench|FRAME|CANVAS' 2>&1 \\",
        "  && echo \"done: ${USER} $(date +%s)\" > /tmp/out.log # run full benchmark",
    ]
    .iter()
    .cycle()
    .take(24)
    .map(|s| s.chars().collect())
    .collect();
    let syntax_ms = measure_median(5, 50, || {
        let toks = crate::app::editor::syntax::tokens(&ed_lines);
        black_box(toks.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("EDITOR   syntax_tokens (24 shell lines):      {:8.3} ms", syntax_ms);

    // 8. Canvas::ring (1000x800) and Canvas::round_gradient (600x400)
    let mut canvas = Canvas::new();
    canvas.resize(1920, 1080);
    let ring_ms = measure_median(3, 20, || {
        canvas.ring(Rect { x: 100, y: 100, w: 1000, h: 800 }, 10, 2, 0x3E63DD);
        black_box(canvas.pixels[100]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   ring (1000x800, r=10, w=2):          {:8.3} ms", ring_ms);

    let grad_ms = measure_median(3, 20, || {
        canvas.round_gradient(Rect { x: 100, y: 100, w: 600, h: 400 }, 10, 0x3E63DD, 0x1E293B, true);
        black_box(canvas.pixels[100]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   round_gradient (600x400, sheen):     {:8.3} ms", grad_ms);

    // 9. TextField::draw (100 draws of 60-char field with selection + caret)
    let mut ui_fonts = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
    let mut tf = crate::field::TextField::new("cargo test --release --manifest-path ~/scripts/jot/Cargo.toml");
    tf.anchor = Some(10);
    tf.cursor = 45;
    let tf_clip = Rect { x: 0, y: 0, w: 1920, h: 1080 };
    let field_ms = measure_median(5, 50, || {
        for _ in 0..100 {
            let end = tf.draw(&mut canvas, &mut ui_fonts.ui, 20, 20, 0xE6E6E8, 0x3E63DD, true, tf_clip);
            black_box(end);
        }
    })
    .as_secs_f64()
        * 1000.0;
    println!("UI       textfield_draw (100x with sel):      {:8.3} ms", field_ms);

    println!("===============================================================\n");
}

#[test]
#[ignore]
fn bench_round3() {
    println!("\n==================== JOT ROUND 3 BENCHMARK ====================");

    // 1. automate::plain (used by /tee & triggers) on 3 MB ANSI burst
    let ansi_burst: Vec<u8> = {
        let mut v = Vec::with_capacity(3 * 1024 * 1024);
        for i in 0..35_000 {
            v.extend_from_slice(
                format!("\x1b[32m2026-12-09T10:15:{:02}Z\x1b[0m \x1b[1;34mINFO\x1b[0m worker-{i}: processed 12.4 MiB in 14ms (ok)\r\n", i % 60).as_bytes(),
            );
        }
        v
    };
    let plain_ms = measure_median(2, 10, || {
        let s = crate::app::automate::plain(&ansi_burst);
        black_box(s.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("AUTOMATE plain (35k ANSI lines / ~3 MB):      {:8.3} ms", plain_ms);

    // 2. links::tokens + links::hosts on 60 realistic 200-char terminal rows
    let rows_chars: Vec<Vec<char>> = {
        let templates = [
            "pub fn render_frame(x: 1280, y: 720, size: 12.4 MiB) -> 14ms // #3E63DD uuid 550e8400-e29b-41d4-a716-446655440000 v1.2.3",
            "2026-12-09T09:12:45Z listening on 192.168.1.20:8080 and localhost:5173 contact dev@example.com commit a1b2c3d4e5",
            "ERROR [worker-04] 10.0.19041.1 took 2m30s processed 4.0G of data rgb(229, 72, 77) hsl(151 55% 42%) http://127.0.0.1:3000/api",
            "    for (i, cell) in cells.iter().enumerate() { let count = 42; let total = 1024; } // plain code row with numbers 100 200 300",
        ];
        (0..60)
            .map(|r| {
                let mut v: Vec<char> = templates[r % templates.len()].chars().collect();
                v.resize(200, ' ');
                v
            })
            .collect()
    };
    let tokens_ms = measure_median(3, 20, || {
        let mut n = 0usize;
        for row in &rows_chars {
            n += crate::app::links::tokens(row).len();
        }
        black_box(n);
    })
    .as_secs_f64()
        * 1000.0;
    println!("LINKS    tokens (60x200 code/log rows):       {:8.3} ms", tokens_ms);

    let hosts_ms = measure_median(3, 20, || {
        let mut n = 0usize;
        for row in &rows_chars {
            n += crate::app::links::hosts(row).len();
        }
        black_box(n);
    })
    .as_secs_f64()
        * 1000.0;
    println!("LINKS    hosts (60x200 code/log rows):        {:8.3} ms", hosts_ms);

    // 3. card::file_lines on src/app.rs at line 5800 (hovering a file:line link)
    let app_rs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app.rs");
    let file_lines_ms = measure_median(3, 20, || {
        let got = crate::app::card::file_lines(&app_rs, Some(5800));
        black_box(got.as_ref().map_or(0, Vec::len));
    })
    .as_secs_f64()
        * 1000.0;
    println!("CARD     file_lines (src/app.rs:5800):        {:8.3} ms", file_lines_ms);

    // 4. card::folder_items on a directory with 2,000 files
    let tmp_dir = std::env::temp_dir().join(format!("jot-card-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    for i in 0..2000 {
        let name = if i % 20 == 0 { format!("photo_{i:04}.PNG") } else { format!("Item_{i:04}_file.txt") };
        let _ = std::fs::File::create(tmp_dir.join(name));
    }
    let folder_ms = measure_median(1, 5, || {
        let (items, count, media) = crate::app::card::folder_items(&tmp_dir, 12);
        black_box((items.len(), count, media.len()));
    })
    .as_secs_f64()
        * 1000.0;
    let _ = std::fs::remove_dir_all(&tmp_dir);
    println!("CARD     folder_items (2,000 files):          {:8.3} ms", folder_ms);

    // 5. Full-screen LCD text blit at 1x and 4K 2x (for Solid-BG Glyph Cache A/B)
    for (label, scale) in [("1x", 1.0f32), ("4k_2x", 2.0f32)] {
        let mut f = Fonts::new(&default_choice(Some(Lcd::Rgb)), scale);
        let (cw, ch) = (f.cell_w, f.cell_h);
        let ww = (200 * cw).max((1920.0 * scale) as i32);
        let hh = (60 * ch).max((1080.0 * scale) as i32);
        let mut cv = Canvas::new();
        cv.resize(ww, hh);
        let rect = Rect { x: 0, y: 0, w: ww, h: hh };
        for row in &rows_chars {
            for &c in row {
                if c != ' ' {
                    let _ = f.glyph(c, 0);
                }
            }
        }
        let palette = [0xE6E6E8u32, 0x8EC8F6, 0x98C379, 0xE5C07B, 0xE06C75, 0xC678DD];
        let font_gen = f.cache_gen;
        let ms = measure_median(3, 15, || {
            cv.fill(rect, 0x161618);
            for (y, row) in rows_chars.iter().enumerate() {
                let top = y as i32 * ch;
                let clip = Rect { x: 0, y: top, w: ww, h: ch };
                for (x, &c) in row.iter().enumerate() {
                    if c != ' ' {
                        let g = f.glyph(c, 0);
                        let fg = palette[(x / 8 + y) % palette.len()];
                        cv.glyph_solid(g, x as i32 * cw, top, fg, 0x161618, font_gen, clip);
                    }
                }
            }
            black_box(cv.pixels[0]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("CANVAS   full_screen_lcd_multi_fg_{label:<5}:      {:8.3} ms ({:.1} FPS)", ms, 1000.0 / ms);
    }

    println!("===============================================================\n");
}

#[test]
#[ignore]
fn bench_round4() {
    println!("\n==================== JOT ROUND 4 (NEW HOT PATHS) BENCHMARK ====================");

    // 1. Kitty graphics RGBA -> ARGB pixel unpack (1920x1080 = 8.3 MB raw RGBA)
    let rgba_1080p: Vec<u8> = (0..(1920 * 1080 * 4)).map(|i| ((i * 37 + 13) & 0xFF) as u8).collect();
    let kitty_unpack_ms = measure_median(3, 15, || {
        let px = crate::vt::unpack_kitty_pixels(&rgba_1080p, crate::vt::sys::GHOSTTY_KITTY_IMAGE_FORMAT_RGBA).unwrap();
        black_box(px[0] ^ px[px.len() - 1]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("KITTY    picture_unpack (1920x1080 RGBA):     {:8.3} ms", kitty_unpack_ms);

    // 2. Canvas::picture scaled blit (1280x720 -> 1920x1080, mixed opaque + semi-transparent)
    let mut cv_pic = Canvas::new();
    cv_pic.resize(1920, 1080);
    cv_pic.fill(Rect { x: 0, y: 0, w: 1920, h: 1080 }, 0x161618);
    let src_w = 1280u32;
    let src_h = 720u32;
    let pic_opaque: Vec<u32> = (0..(src_w * src_h) as usize)
        .map(|i| 0xFF00_0000 | (((i * 7) & 0xFF) as u32) << 16 | (((i * 13) & 0xFF) as u32) << 8 | ((i * 29) & 0xFF) as u32)
        .collect();
    let pic_alpha: Vec<u32> = (0..(src_w * src_h) as usize)
        .map(|i| {
            let a = if (i / src_w as usize) % 4 == 0 { 180u32 } else { 255u32 };
            (a << 24) | (((i * 7) & 0xFF) as u32) << 16 | (((i * 13) & 0xFF) as u32) << 8 | ((i * 29) & 0xFF) as u32
        })
        .collect();
    let dst_rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };
    let pic_opaque_ms = measure_median(3, 15, || {
        cv_pic.picture(&pic_opaque, src_w, (0, 0, src_w, src_h), dst_rect, dst_rect);
        black_box(cv_pic.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   picture_blit_opaque (720p->1080p):   {:8.3} ms", pic_opaque_ms);

    let pic_alpha_ms = measure_median(3, 15, || {
        cv_pic.picture(&pic_alpha, src_w, (0, 0, src_w, src_h), dst_rect, dst_rect);
        black_box(cv_pic.pixels[0]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   picture_blit_alpha (720p->1080p):    {:8.3} ms", pic_alpha_ms);

    // 3. Canvas::snapshot downscale (3840x2160 4K pane -> 260px drag thumbnail, 20x)
    let mut cv_4k = Canvas::new();
    cv_4k.resize(3840, 2160);
    cv_4k.fill(Rect { x: 0, y: 0, w: 3840, h: 2160 }, 0x1E2028);
    let r4k = Rect { x: 0, y: 0, w: 3840, h: 2160 };
    let snap_ms = measure_median(3, 25, || {
        for _ in 0..20 {
            let (px, w, h) = cv_4k.snapshot(r4k, 260);
            black_box((px[0], w, h));
        }
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   snapshot_downscale (4K->260px x20):  {:8.3} ms", snap_ms);

    // 4. Canvas::blit translucent overlay (600x400 @ alpha=190, 20x)
    let ghost: Vec<u32> = (0..(600 * 400)).map(|i| ((i * 19) & 0x00FF_FFFF) as u32).collect();
    let blit_alpha_ms = measure_median(3, 25, || {
        for _ in 0..20 {
            cv_pic.blit(&ghost, 600, 400, 100, 100, 190);
        }
        black_box(cv_pic.pixels[100 * 1920 + 100]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("CANVAS   blit_alpha (600x400 @ a=190 x20):    {:8.3} ms", blit_alpha_ms);

    // 5. Mux wire protocol encode + decode roundtrip (Welcome with 8 panes x 128 KB logs + 500 Output frames)
    let panes: Vec<crate::mux::Held> = (0..8)
        .map(|i| crate::mux::Held {
            pane: i + 1,
            pid: 1000 + i as i32,
            cmd: format!("/usr/bin/zsh --login --pane-{i}"),
            log: vec![b'A' + (i as u8); 128 * 1024],
            tee: Some(crate::mux::TeeState { path: format!("/tmp/jot-pane-{i}.log"), lines: 4200, all: true, armed: false }),
            queue: crate::mux::Queue {
                items: (0..12).map(|k| format!("cargo test --release --test suite_{k}")).collect(),
                paused: false,
                after: vec![(1, "echo done".into())],
                restarting: false,
            },
        })
        .collect();
    let welcome = crate::mux::ToClient::Welcome { layout: "workspace main\n  pane 1 /home/user/project\n".repeat(40), panes };
    let out_chunk = crate::mux::ToClient::Output { pane: 1, bytes: vec![b'x'; 4096] };
    let mux_ms = measure_median(3, 15, || {
        let wbytes = welcome.encode();
        let wdec = crate::mux::ToClient::decode(&wbytes[4..]).unwrap();
        black_box(&wdec);
        let mut total = 0usize;
        for _ in 0..500 {
            let b = out_chunk.encode();
            let d = crate::mux::ToClient::decode(&b[4..]).unwrap();
            if let crate::mux::ToClient::Output { bytes, .. } = d {
                total += bytes.len();
            }
        }
        black_box(total);
    })
    .as_secs_f64()
        * 1000.0;
    println!("MUX      frame_roundtrip (Welcome+500 Out):   {:8.3} ms", mux_ms);

    println!("===============================================================================\n");
}

#[test]
#[ignore]
fn bench_round5() {
    println!("\n==================== JOT ROUND 5 (DEEP AUDIT HOT PATHS) BENCHMARK ====================");

    let theme = Theme::by_name("dark");

    // 1. Deep scrollback screen_row & screen_row_chars (active prompt row at bottom of 10k scrollback)
    let mut deep_term = Terminal::new(200, 60, 10_000, theme, Box::new(|_| {}));
    let mut bulk = Vec::with_capacity(10_500 * 96);
    for i in 0..10_500 {
        bulk.extend_from_slice(
            format!("\x1b[32m[{i:05}]\x1b[0m \x1b[1;34mINFO\x1b[0m compiling crate_mod_{i} src/app/links.rs:{i} -> ok != err\r\n").as_bytes(),
        );
    }
    deep_term.write(&bulk);
    let (sb_total, _, _) = deep_term.scrollbar();
    let active_row = sb_total.saturating_sub(2);
    let mut cell_buf = Vec::new();
    let deep_srow_ms = measure_median(3, 25, || {
        deep_term.screen_row(active_row, 200, &mut cell_buf);
        black_box(cell_buf.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       deep_screen_row (10k sb, 200 cols):  {:8.3} ms", deep_srow_ms);

    let mut char_buf = Vec::new();
    let deep_schar_ms = measure_median(3, 25, || {
        deep_term.screen_row_chars(active_row, 200, &mut char_buf);
        black_box(char_buf.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       deep_screen_row_chars (10k sb):      {:8.3} ms", deep_schar_ms);

    // 2. mark_selected + selected_at on 10k scrollback with active selection
    deep_term.select_rows((10, active_row.saturating_sub(5)), (150, active_row));
    let mut sel_row = vec![Cell::default(); 200];
    let mark_sel_ms = measure_median(2, 15, || {
        deep_term.mark_selected(active_row.saturating_sub(2), &mut sel_row);
        let hit = deep_term.selected_at((80, active_row.saturating_sub(2)));
        black_box((sel_row[80].selected, hit));
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       mark_selected + selected_at (10k):   {:8.3} ms", mark_sel_ms);

    // 3. VT encode_paste (1 MB text with newlines & brackets)
    let paste_1m = "cargo test --release --manifest-path ~/scripts/jot/Cargo.toml\r\n".repeat(16_384);
    let paste_ms = measure_median(3, 20, || {
        let enc = deep_term.encode_paste(&paste_1m);
        black_box(enc.len());
    })
    .as_secs_f64()
        * 1000.0;
    println!("VT       encode_paste (1 MB text):            {:8.3} ms", paste_ms);

    // 4. Kitty RGB 1080p unpack
    let rgb_1080p: Vec<u8> = (0..(1920 * 1080 * 3)).map(|i| ((i * 29 + 7) & 0xFF) as u8).collect();
    let kitty_rgb_ms = measure_median(3, 15, || {
        let px = crate::vt::unpack_kitty_pixels(&rgb_1080p, crate::vt::sys::GHOSTTY_KITTY_IMAGE_FORMAT_RGB).unwrap();
        black_box(px[0] ^ px[px.len() - 1]);
    })
    .as_secs_f64()
        * 1000.0;
    println!("KITTY    picture_unpack_rgb (1080p RGB):      {:8.3} ms", kitty_rgb_ms);

    // 5. Mixed per-pane text size glyph_solid (alternating 2 font_gens, 2 panes of 100x60 @ 1x)
    {
        let mut fa = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
        let mut choice_b = default_choice(Some(Lcd::Rgb));
        choice_b.size = 15.0;
        let mut fb = Fonts::new(&choice_b, 1.0);
        let mut cv = Canvas::new();
        cv.resize(1920, 1080);
        let sample = b"pub fn render_pane(canvas: &mut Canvas, id: PaneId) -> Result<usize, Error> { total += 1; }";
        for &b in sample {
            if b != b' ' {
                let _ = fa.glyph(b as char, 0);
                let _ = fb.glyph(b as char, 0);
            }
        }
        let mixed_ms = measure_median(3, 20, || {
            for pane in 0..2 {
                let f = if pane == 0 { &mut fa } else { &mut fb };
                let (cw, ch, fgen) = (f.cell_w, f.cell_h, f.cache_gen);
                let x_off = pane * 960;
                for y in 0..40 {
                    let top = y * ch;
                    let clip = Rect { x: x_off, y: top, w: 960, h: ch };
                    for (x, &b) in sample.iter().enumerate() {
                        if b != b' ' {
                            let g = f.glyph(b as char, 0);
                            cv.glyph_solid(g, x_off + x as i32 * cw, top, 0xE6E6E8, 0x161618, fgen, clip);
                        }
                    }
                }
            }
            black_box(cv.pixels[0]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("CANVAS   mixed_pane_fontsize_solid (2 panes): {:8.3} ms", mixed_ms);
    }

    // 6. Prefixed-token ligature shaping (tests low-bit multiplicative hash avalanche!)
    {
        let prefix_rows: Vec<Vec<char>> = [
            "--color --count --check --clean --clone --close --clear --click --clamp --class --cache --cargo",
            "0x123456 0xabcdef 0x000000 0xffff00 0x3e63dd 0x161618 0xe6e6e8 0x8ec8f6 0x98c379 0xe5c07b 0xe06c75",
            "std::vec std::rc:: std::io:: std::fs:: std::fmt std::mem std::ptr std::env std::net std::ops std::cmp",
            "->foo ->bar ->baz ->qux ->ok! ->err ->val ->len ->cap ->ptr ->ref ->mut ->box ->arc ->map ->set ->vec",
        ]
        .iter()
        .cycle()
        .take(60)
        .map(|s| s.chars().collect())
        .collect();
        let mut f_lig = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
        let mut rbuf = String::with_capacity(200);
        let lig_prefix_ms = measure_median(3, 25, || {
            let mut hits = 0usize;
            for row in &prefix_rows {
                f_lig.shape_chars_row(row, false, &mut rbuf, |_, _| hits += 1);
            }
            black_box(hits);
        })
        .as_secs_f64()
            * 1000.0;
        println!("FONT     ligature_prefixed_tokens (60 rows):  {:8.3} ms", lig_prefix_ms);
    }

    // 7. Canvas::fill partial-width (sidebar open at 4K) & Canvas::fill_except (4K + 4 split panes)
    {
        let mut cv4 = Canvas::new();
        cv4.resize(3840, 2160);
        let sidebar_pane = Rect { x: 260, y: 40, w: 3580, h: 2120 };
        let partial_fill_ms = measure_median(3, 20, || {
            cv4.fill(sidebar_pane, 0x161618);
            black_box(cv4.pixels[40 * 3840 + 260]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("CANVAS   fill_4k_sidebar_pane (3580x2120):    {:8.3} ms", partial_fill_ms);

        let whole4 = Rect { x: 0, y: 0, w: 3840, h: 2160 };
        let holes = [
            Rect { x: 268, y: 72, w: 1770, h: 1020 },
            Rect { x: 2050, y: 72, w: 1770, h: 1020 },
            Rect { x: 268, y: 1120, w: 1770, h: 1020 },
            Rect { x: 2050, y: 1120, w: 1770, h: 1020 },
        ];
        let fill_exc_ms = measure_median(3, 20, || {
            cv4.fill_except(whole4, &holes, 0x101012);
            black_box(cv4.pixels[0]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("CANVAS   fill_except_4k_4panes:               {:8.3} ms", fill_exc_ms);
    }

    // 8. Canvas::icon (200x 16px & 24px icons) + Canvas::text_fit (100 truncated labels)
    {
        let mut cv = Canvas::new();
        cv.resize(1920, 1080);
        cv.fill(Rect { x: 0, y: 0, w: 1920, h: 1080 }, 0x161618);
        let clip = Rect { x: 0, y: 0, w: 1920, h: 1080 };
        let icons = [
            crate::canvas::icons::PROG_CLAUDE,
            crate::canvas::icons::PROG_RUST,
            crate::canvas::icons::PROG_GIT,
            crate::canvas::icons::PROG_NVIM,
            crate::canvas::icons::PROG_PYTHON,
            crate::canvas::icons::PROG_NODE,
            crate::canvas::icons::PROG_DOCKER,
            crate::canvas::icons::PROG_GO,
        ];
        // Warm icon masks
        for &ic in &icons {
            cv.icon(ic, 16, 10, 10, 0xE6E6E8, clip);
            cv.icon(ic, 24, 40, 10, 0xE6E6E8, clip);
        }
        let icon_ms = measure_median(5, 30, || {
            for i in 0..200 {
                let ic = icons[i % icons.len()];
                let sz = if i & 1 == 0 { 16 } else { 24 };
                cv.icon(ic, sz, ((i * 28) % 1800) as i32, ((i / 60) * 30 + 20) as i32, 0xE6E6E8, clip);
            }
            black_box(cv.pixels[20 * 1920]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("CANVAS   icon_blit (200x 16px/24px icons):    {:8.3} ms", icon_ms);

        let mut f_ui = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
        let text_fit_ms = measure_median(5, 30, || {
            let mut sum = 0i32;
            for i in 0..100 {
                sum += cv.text_fit(&mut f_ui.ui, "woodwind: ~/scripts/jot/src/app/promptchips.rs — cargo test --release", 20, (i * 10) % 1040, 180, 0xE6E6E8, clip);
            }
            black_box(sum);
        })
        .as_secs_f64()
            * 1000.0;
        println!("CANVAS   text_fit_trunc (100 labels, LCD):    {:8.3} ms", text_fit_ms);
    }

    // 9. fsprobe::meta (1,000 local stats)
    {
        let cargo_toml = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let fs_ms = measure_median(3, 20, || {
            let mut hits = 0usize;
            for _ in 0..1000 {
                if crate::fsprobe::meta(&cargo_toml) == crate::fsprobe::Meta::File {
                    hits += 1;
                }
            }
            black_box(hits);
        })
        .as_secs_f64()
            * 1000.0;
        println!("FSPROBE  local_meta (1,000 stats):            {:8.3} ms", fs_ms);
    }

    // 10. watch::Filter::pass on 1,000 small 4 KB PTY chunks (chunk-level setup overhead)
    {
        let small_chunk: Vec<u8> = (0..40)
            .map(|i| format!("\x1b[32mINFO\x1b[0m line {i}: normal heartbeat ok latency=0.4ms seq={i}\n"))
            .collect::<String>()
            .into_bytes();
        let watch_chunks_ms = measure_median(2, 10, || {
            let mut f = crate::app::watch::Filter::new_active("error");
            let mut total = 0usize;
            for _ in 0..1000 {
                let (out, _) = f.pass(&small_chunk);
                total += out.len();
            }
            black_box(total);
        })
        .as_secs_f64()
            * 1000.0;
        println!("WATCH    filter_pass_1000_4k_chunks:          {:8.3} ms", watch_chunks_ms);
    }

    // 11. palette::score on 1,200 theme names (single-word miss-heavy query, Ctrl-K)
    {
        let themes: Vec<String> = (0..1200)
            .map(|i| format!("Catppuccin Solarized Gruvbox Nord Tokyo Night Variant #{i}"))
            .collect();
        let pal_1200_ms = measure_median(5, 30, || {
            let mut sum = 0i64;
            for t in &themes {
                if let Some(s) = crate::palette::score(t, "dracula", false) {
                    sum += s as i64;
                }
            }
            black_box(sum);
        })
        .as_secs_f64()
            * 1000.0;
        println!("SEARCH   palette_score_1200_miss:             {:8.3} ms", pal_1200_ms);
    }

    println!("======================================================================================\n");
}

/// Android / Mobile benchmark suite (1080x2400 @ 3.0x HiDPI, grayscale fonts, mobile UI & runtime).
/// Run with:
///   taskset -c 0-15 cargo test --release --bin jot bench_android -- --ignored --nocapture --test-threads=1
#[test]
#[ignore]
fn bench_android() {
    use crate::mobile::bench_hooks as mb;

    println!("\n==================== JOT ANDROID / MOBILE BENCHMARK (1080x2400 @ 3x) ====================");

    let ansi = sample_ansi_screen(120, 40);
    let mut m = mb::new_phone(1080, 2400, 3.0);
    mb::seed_fleet(&mut m, &ansi, 2500);

    // 1. Page transition blend (into + out) at 1080x2400
    let trans_ms = measure_median(3, 15, || {
        let a = mb::bench_page_blend(&mut m, true);
        let b = mb::bench_page_blend(&mut m, false);
        black_box(a ^ b);
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID TRANS    page_blend_1080x2400 (into+out): {:8.3} ms", trans_ms);

    // 2. Terminal draw @ 3x dirty (new ANSI output)
    let term_dirty_ms = measure_median(3, 15, || {
        let v = mb::bench_draw_terminal(&mut m, Some(b"\x1b[32mINFO\x1b[0m frame ok #3E63DD\r\n"));
        black_box(v);
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID TERMINAL draw_term_3x_dirty (1080x2400):  {:8.3} ms", term_dirty_ms);

    // 3. Terminal draw @ 3x static (no VT change, e.g. overlay/swipe animation)
    let _ = mb::bench_draw_terminal(&mut m, None);
    let term_static_ms = measure_median(3, 15, || {
        let v = mb::bench_draw_terminal(&mut m, None);
        black_box(v);
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID TERMINAL draw_term_3x_static (1080x2400): {:8.3} ms", term_static_ms);

    // 4. fit_stretch on 40 realistic wide 120-col lines squeezed to 46 cols
    {
        let mk = |s: &str| -> Vec<Cell> { s.chars().map(|ch| Cell { ch, ..Default::default() }).collect() };
        let samples = [
            mk(&format!("{} woodwind > jot {}", "─".repeat(80), "─".repeat(20))),
            mk(&format!("│ > Claude Code editing src/canvas.rs{}│", " ".repeat(75))),
            mk(&format!("  ~/scripts/jot{}main  3.2s  ✓", " ".repeat(82))),
            mk("The landing page shows all active workspaces and recent terminals cleanly without truncation."),
        ];
        let lines: Vec<Vec<Cell>> = (0..40).map(|i| samples[i % samples.len()].clone()).collect();
        let fit_ms = measure_median(5, 30, || {
            black_box(mb::bench_fit_stretch(&lines, 46));
        })
        .as_secs_f64()
            * 1000.0;
        println!("ANDROID TERMINAL fit_stretch (40 wide lines):     {:8.3} ms", fit_ms);
    }

    // 5. Home list draw @ 3x (24 terms across 6 workspaces)
    let home_ms = measure_median(3, 15, || {
        black_box(mb::bench_draw_home(&mut m, ""));
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID HOME     draw_home_3x (24 terms, 6 ws):   {:8.3} ms", home_ms);

    // 6. Home list draw with active filter query
    let home_filter_ms = measure_median(3, 15, || {
        black_box(mb::bench_draw_home(&mut m, "kernel"));
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID HOME     draw_home_filter (24 terms):     {:8.3} ms", home_filter_ms);

    // 7. Settings page draw @ 3x
    let settings_ms = measure_median(3, 15, || {
        black_box(mb::bench_draw_settings(&mut m));
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID SETTINGS draw_settings_3x (1080x2400):    {:8.3} ms", settings_ms);

    // 8. Long-press pane menu (2000-line command output) + 1 draw frame
    let menu_ms = measure_median(3, 15, || {
        black_box(mb::bench_pane_menu_and_draw(&mut m));
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID MENU     pane_menu_2000_sb (press+draw):  {:8.3} ms", menu_ms);

    // 9. Answers parser (500x Claude menu + 500x plain terminal lines)
    {
        let to_lines = |s: &str| -> Vec<Vec<char>> { s.lines().map(|l| l.chars().collect()).collect() };
        let menu_lines = to_lines(
            "Building jot...\n\nDo you want to proceed?\n❯ 1. Yes, run tests now\n  2. Yes, and remember for this session\n  3. No, let me edit first\n\n",
        );
        let plain_lines = to_lines(
            "compiling jot v0.4.0\nfinished release target in 1.2s\nrunning 84 tests\ntest result: ok. 84 passed; 0 failed\nuser@woodwind:~/scripts/jot$ \n",
        );
        let ans_ms = measure_median(5, 30, || {
            let mut sum = 0usize;
            for _ in 0..500 {
                sum += mb::bench_answers(&menu_lines, &plain_lines);
            }
            black_box(sum);
        })
        .as_secs_f64()
            * 1000.0;
        println!("ANDROID ANSWERS  choices_parse (1000x):           {:8.3} ms", ans_ms);
    }

    // 10. Fling velocity + OverScroller spline (1000x)
    let fling_ms = measure_median(5, 30, || {
        let mut sum = 0.0f32;
        for _ in 0..1000 {
            sum += mb::bench_fling(&mut m);
        }
        black_box(sum);
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID FLING    spline_velocity (1000x):         {:8.3} ms", fling_ms);

    // 11. Terminal page Find across 2500-line scrollback
    let tfind_ms = measure_median(3, 15, || {
        black_box(mb::bench_tfind(&mut m, "gpu_upload"));
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID TERMPAGE tfind_search (2.5k sb):          {:8.3} ms", tfind_ms);

    // 12. Present damage diff + shown update (1080x2400, 1 dirty row)
    let present_ms = measure_median(3, 15, || {
        black_box(mb::bench_present_damage_diff(&mut m));
    })
    .as_secs_f64()
        * 1000.0;
    println!("ANDROID PRESENT  damage_diff_1080x2400 (1 row):   {:8.3} ms", present_ms);

    // 13-16. Android 3x Canvas microbenchmarks (1080x2400, grayscale fonts)
    {
        let mut cv = Canvas::new();
        cv.resize(1080, 2400);
        let clip = Rect { x: 0, y: 0, w: 1080, h: 2400 };
        cv.fill(clip, 0x0E1015);

        // 13. Grayscale glyph blit @ 3x (46x40 terminal grid)
        let mut f_gray = Fonts::new(&default_choice(None), 3.0);
        let (cw, ch) = (f_gray.cell_w, f_gray.cell_h);
        let chars: Vec<char> = "pub fn render_frame(x: i32) -> Result<u32> { return Ok(42); }".chars().collect();
        let gray_blit_ms = measure_median(3, 20, || {
            for r in 0..40usize {
                let y = 140 + r as i32 * ch;
                for c in 0..46usize {
                    let ch_c = chars[(r * 7 + c) % chars.len()];
                    let g = f_gray.glyph(ch_c, 0);
                    cv.glyph(g, c as i32 * cw, y, 0xE6E6E8, clip);
                }
            }
            black_box(cv.pixels[500 * 1080 + 500]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("ANDROID CANVAS   gray_glyph_blit_3x (46x40):      {:8.3} ms", gray_blit_ms);

        // 14. Full-screen 1080x2400 scrim blend (alpha=140)
        let scrim_ms = measure_median(3, 20, || {
            cv.round_fill(clip, 0, 0x000000, 140);
            black_box(cv.pixels[1200 * 1080 + 540]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("ANDROID CANVAS   scrim_1080x2400 (alpha=140):     {:8.3} ms", scrim_ms);

        // 15. Workspace glass icons (40x 48px/60px icon_gradient)
        let icons_list = crate::canvas::icons::WORKSPACE;
        let glass_ms = measure_median(3, 20, || {
            for i in 0..40usize {
                let sz = if i % 2 == 0 { 48 } else { 60 };
                let x = 40 + (i as i32 % 8) * 120;
                let y = 200 + (i as i32 / 8) * 120;
                cv.icon_gradient(icons_list[i % icons_list.len()], sz, x, y, 0x7AA2F7, 0x3E63DD, true, clip);
            }
            black_box(cv.pixels[220 * 1080 + 60]);
        })
        .as_secs_f64()
            * 1000.0;
        println!("ANDROID CANVAS   icon_gradient_3x (40x 48/60px):  {:8.3} ms", glass_ms);

        // 16. UI text grayscale @ 3x (100 labels, 48px)
        let mut ui_3x = crate::font::ui_font(crate::font::INTERFACE_DEFAULT, 48.0);
        let ui_gray_ms = measure_median(3, 20, || {
            let mut sum = 0i32;
            for i in 0..100 {
                sum += cv.text_fit(&mut ui_3x, "woodwind · ~/scripts/jot/src/mobile/draw.rs — claude", 60, (i * 22) % 2300, 720, 0xE6E6E8, clip);
            }
            black_box(sum);
        })
        .as_secs_f64()
            * 1000.0;
        println!("ANDROID CANVAS   ui_text_gray_3x (100 labels):    {:8.3} ms", ui_gray_ms);
    }

    println!("=========================================================================================\n");
}

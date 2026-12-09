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
        for _ in 0..5 {
            let mut fonts = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
            let t0 = Instant::now();
            let mut hits = 0usize;
            for row in &rows_chars {
                let mut i = 0;
                while i < row.len() {
                    if !row[i].is_ascii_graphic() {
                        i += 1;
                        continue;
                    }
                    let mut j = i;
                    while j < row.len() && row[j].is_ascii_graphic() {
                        j += 1;
                    }
                    if j - i >= 2 && row[i..j].iter().any(|&c| "=<>!-|&*/:.+~#_%^?;\\[]{}()w".contains(c)) {
                        let run: String = row[i..j].iter().collect();
                        if let Some(ids) = fonts.shape(&run, false) {
                            hits += ids.len();
                        }
                    }
                    i = j;
                }
            }
            black_box(hits);
            times.push(t0.elapsed());
        }
        times.sort();
        times[times.len() / 2].as_secs_f64() * 1000.0
    };
    println!("FRAME    ligature_shape_cold (60x200 rows):   {:8.3} ms", shape_cold_ms);

    let mut fonts_warm = Fonts::new(&default_choice(Some(Lcd::Rgb)), 1.0);
    let shape_warm_ms = measure_median(5, 30, || {
        let mut hits = 0usize;
        for row in &rows_chars {
            let mut i = 0;
            while i < row.len() {
                if !row[i].is_ascii_graphic() {
                    i += 1;
                    continue;
                }
                let mut j = i;
                while j < row.len() && row[j].is_ascii_graphic() {
                    j += 1;
                }
                if j - i >= 2 && row[i..j].iter().any(|&c| "=<>!-|&*/:.+~#_%^?;\\[]{}()w".contains(c)) {
                    let run: String = row[i..j].iter().collect();
                    if let Some(ids) = fonts_warm.shape(&run, false) {
                        hits += ids.len();
                    }
                }
                i = j;
            }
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
    const LIG_SYM: [bool; 128] = {
        let mut t = [false; 128];
        let s = b"=<>!-|&*/:.+~#_%^?;\\[]{}()";
        let mut i = 0;
        while i < s.len() {
            t[s[i] as usize] = true;
            i += 1;
        }
        t
    };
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
            let mut run_bg = dbg;
            let mut run_x0 = 0i32;
            let mut run_w = 0i32;
            for (x, c) in cells.iter().enumerate() {
                let bg = c.bg.unwrap_or(dbg);
                let cx = x as i32 * cw;
                if bg != dbg {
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
            if cells.iter().any(|c| c.ch == '#' || c.ch == '(') {
                chars_b.clear();
                chars_b.extend(cells.iter().map(|c| if c.ch == '\0' { ' ' } else { c.ch }));
                let spans = crate::app::links::color_spans(&chars_b);
                black_box(spans.len());
            }
            ligs_b.clear();
            let mut any_lig = false;
            let mut i = 0;
            while i < cells.len() {
                if !cells[i].ch.is_ascii_graphic() {
                    i += 1;
                    continue;
                }
                let bold = cells[i].flags & vt::BOLD != 0;
                let mut j = i;
                let mut has_sym = false;
                let mut prev_w = false;
                while j < cells.len() && cells[j].ch.is_ascii_graphic() && (cells[j].flags & vt::BOLD != 0) == bold {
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
                            ligs_b.resize(cells.len(), 0);
                            any_lig = true;
                        }
                        for &(k, id) in diffs {
                            ligs_b[i + k as usize] = id;
                        }
                    }
                }
                i = j;
            }
            let mut last_pair = (u32::MAX, u32::MAX, 0u32);
            for (x, c) in cells.iter().enumerate() {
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
                canvas.glyph(g, x as i32 * cw, top, fg, line);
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
        crate::mux::server::run(&sock_srv, None);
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

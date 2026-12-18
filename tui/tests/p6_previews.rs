//! Phase 6 through the rendered screen: syntax colours in the viewer and
//! quick view, image previews, the git status column, and small sizes.

mod common;

use common::*;
use crossterm::event::KeyModifiers;
use farm_tui::app::preview::{MAX_DIMENSION, MAX_KEPT, decode_limited, is_image};
use farm_tui::app::{App, AppConfig, Screen};
use farm_tui::event::AppEvent;
use farm_tui::settings::LoadedConfig;
use farm_tui::theme::{ColorCapability, ColorMode};
use image::{ImageBuffer, Rgba, RgbaImage};
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const NONE: KeyModifiers = KeyModifiers::NONE;
const WAIT: Duration = Duration::from_secs(30);
/// Darcula's keyword colour.
const KEYWORD: Color = Color::Rgb(0xcc, 0x78, 0x32);

fn configure(app: &mut App, toml: &str) {
    app.apply_config(LoadedConfig::from_text(toml, None));
}

/// Ticks and renders until `done` holds for the buffer, or panics.
fn render_until(app: &mut App, w: u16, h: u16, done: impl Fn(&Buffer) -> bool) -> Buffer {
    let start = Instant::now();
    loop {
        app.handle_event(AppEvent::Tick(Instant::now()));
        let buf = render(app, w, h);
        if done(&buf) {
            return buf;
        }
        assert!(start.elapsed() < WAIT, "timed out:\n{}", dump(&buf));
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The foreground of the first cell of `needle` on the first row holding it.
fn fg_of(buf: &Buffer, needle: &str) -> Option<Color> {
    let rows = lines(buf);
    let y = rows.iter().position(|l| l.contains(needle))?;
    let byte = rows[y].find(needle)?;
    let x = unicode_width::UnicodeWidthStr::width(&rows[y][..byte]) as u16;
    Some(buf[(x, y as u16)].fg)
}

const RUST: &str = "// note\nfn main() {\n    let answer = 42;\n}\n";

#[test]
fn viewer_colours_rust_and_f5_toggles() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.rs"), RUST).unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "main.rs");
    fkey(&mut app, 3, NONE);
    assert!(matches!(app.screen(), Screen::Viewer(_)));
    let buf = render_until(&mut app, W, H, |b| fg_of(b, "fn main") == Some(KEYWORD));
    assert!(lines(&buf)[0].contains("Rust"), "{}", lines(&buf)[0]);
    assert!(lines(&buf)[H as usize - 1].contains("Plain"));
    let comment = fg_of(&buf, "note").unwrap();
    assert_ne!(comment, KEYWORD);
    assert_ne!(fg_of(&buf, "42"), fg_of(&buf, "answer"));

    fkey(&mut app, 5, NONE);
    let buf = render(&mut app, W, H);
    assert!(!lines(&buf)[0].contains("Rust"));
    assert!(lines(&buf)[H as usize - 1].contains("Syntax"));
    assert_eq!(fg_of(&buf, "fn main"), fg_of(&buf, "answer"));
    fkey(&mut app, 5, NONE);
    render_until(&mut app, W, H, |b| fg_of(b, "fn main") == Some(KEYWORD));
}

#[test]
fn config_switches_highlighting_off_and_limits_size() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.rs"), RUST).unwrap();
    for toml in [
        "[viewer]\nsyntax = false\n",
        "[viewer]\nsyntax_max_size = 10\n",
    ] {
        let mut app = app(dir.path(), dir.path());
        configure(&mut app, toml);
        assert!(app.dialog().is_none(), "{toml}");
        goto(&mut app, "main.rs");
        fkey(&mut app, 3, NONE);
        for _ in 0..20 {
            app.handle_event(AppEvent::Tick(Instant::now()));
            std::thread::sleep(Duration::from_millis(5));
        }
        let buf = render(&mut app, W, H);
        assert_eq!(fg_of(&buf, "fn main"), fg_of(&buf, "answer"), "{toml}");
    }
}

#[test]
fn quick_view_highlights_text() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.rs"), RUST).unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "main.rs");
    ctrl(&mut app, 'q');
    render_until(&mut app, W, H, |b| fg_of(b, "fn main") == Some(KEYWORD));
}

/// A frame of the viewer never waits for the highlighter, even right after
/// jumping to the end of a big file.
#[test]
fn viewer_frames_stay_fast_on_a_big_file() {
    let dir = tempfile::tempdir().unwrap();
    let line = "fn f(x: u32) -> u32 { let y = \"s\"; x + 1 } // c\n";
    fs::write(dir.path().join("big.rs"), line.repeat(400_000)).unwrap();
    let mut app = app(dir.path(), dir.path());
    goto(&mut app, "big.rs");
    fkey(&mut app, 3, NONE);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(W, H)).unwrap();
    app.handle_event(AppEvent::Resize(W, H));
    let mut worst = Duration::ZERO;
    let mut frame = |app: &mut App| {
        app.handle_event(AppEvent::Tick(Instant::now()));
        let t = Instant::now();
        terminal.draw(|f| farm_tui::ui::render(f, app)).unwrap();
        worst = worst.max(t.elapsed());
        terminal.backend().buffer().clone()
    };
    let start = Instant::now();
    loop {
        if fg_of(&frame(&mut app), "fn f") == Some(KEYWORD) {
            break;
        }
        assert!(start.elapsed() < WAIT);
    }
    for k in [
        crossterm::event::KeyCode::End,
        crossterm::event::KeyCode::Home,
    ] {
        key(&mut app, k);
        let start = Instant::now();
        loop {
            if fg_of(&frame(&mut app), "fn f") == Some(KEYWORD) {
                break;
            }
            assert!(start.elapsed() < WAIT);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    eprintln!(
        "worst viewer frame on a {} MB file: {worst:?}",
        (line.len() * 400_000) >> 20
    );
    assert!(worst < Duration::from_millis(100), "{worst:?}");
}

fn png(path: &Path, w: u32, h: u32) {
    // Red left, blue right, with a vertical green ramp so that the two
    // halves of a cell differ and half blocks draw `▀`/`▄`, not spaces.
    let img: RgbaImage = ImageBuffer::from_fn(w, h, |x, y| {
        let g = (y * 255 / h.max(1)) as u8;
        if x < w / 2 {
            Rgba([255, g, 0, 255])
        } else {
            Rgba([0, g, 255, 255])
        }
    });
    img.save(path).unwrap();
}

fn halfblocks(buf: &Buffer) -> usize {
    let a = buf.area;
    (a.top()..a.bottom())
        .flat_map(|y| (a.left()..a.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| matches!(buf[(x, y)].symbol(), "▀" | "▄"))
        .count()
}

#[test]
fn quick_view_shows_images_with_half_blocks() {
    let dir = tempfile::tempdir().unwrap();
    png(&dir.path().join("pic.png"), 64, 32);
    let mut app = app(dir.path(), dir.path());
    configure(&mut app, "[preview]\nimages = \"halfblocks\"\n");
    goto(&mut app, "pic.png");
    ctrl(&mut app, 'q');
    let buf = render_until(&mut app, W, H, |b| {
        contains(b, "PNG 64×32") && halfblocks(b) > 20
    });
    assert!(contains(&buf, "half blocks"));
    // Red and blue halves survive.
    let a = buf.area;
    let colors: Vec<Color> = (a.top()..a.bottom())
        .flat_map(|y| (a.left()..a.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| matches!(buf[(x, y)].symbol(), "▀" | "▄"))
        .map(|(x, y)| buf[(x, y)].fg)
        .collect();
    let red = |c: &Color| matches!(c, Color::Rgb(255, _, 0));
    let blue = |c: &Color| matches!(c, Color::Rgb(0, _, 255));
    assert!(colors.iter().any(red), "{colors:?}");
    assert!(colors.iter().any(blue), "{colors:?}");
}

#[test]
fn half_blocks_degrade_with_the_colour_mode() {
    let dir = tempfile::tempdir().unwrap();
    png(&dir.path().join("pic.png"), 32, 32);
    for (mode, ok) in [
        (
            ColorMode::Color(ColorCapability::Indexed256),
            (|c: Color| matches!(c, Color::Indexed(_) | Color::Reset)) as fn(Color) -> bool,
        ),
        (ColorMode::Color(ColorCapability::Basic16), |c| {
            !matches!(c, Color::Indexed(_) | Color::Rgb(..))
        }),
    ] {
        let mut app = App::new(AppConfig {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            theme: 0,
            color: mode,
            home: None,
            size: (W, H),
        })
        .unwrap();
        configure(&mut app, "[preview]\nimages = \"halfblocks\"\n");
        goto(&mut app, "pic.png");
        ctrl(&mut app, 'q');
        let buf = render_until(&mut app, W, H, |b| halfblocks(b) > 10);
        let a = buf.area;
        for y in a.top()..a.bottom() {
            for x in a.left()..a.right() {
                let c = &buf[(x, y)];
                if matches!(c.symbol(), "▀" | "▄") {
                    assert!(ok(c.fg) && ok(c.bg), "{mode:?}: {:?} {:?}", c.fg, c.bg);
                }
            }
        }
    }
    // Monochrome: no half blocks, the image shows as a file.
    let mut app = App::new(AppConfig {
        left: dir.path().to_path_buf(),
        right: dir.path().to_path_buf(),
        theme: 0,
        color: ColorMode::Monochrome,
        home: None,
        size: (W, H),
    })
    .unwrap();
    goto(&mut app, "pic.png");
    ctrl(&mut app, 'q');
    let buf = render(&mut app, W, H);
    assert_eq!(halfblocks(&buf), 0);
    assert!(!contains(&buf, "decoding"));
}

#[test]
fn corrupt_images_and_images_off() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("bad.png"), b"\x89PNG\r\n\x1a\nnot really").unwrap();
    png(&dir.path().join("ok.png"), 8, 8);
    let mut app = app(dir.path(), dir.path());
    configure(&mut app, "[preview]\nimages = \"halfblocks\"\n");
    goto(&mut app, "bad.png");
    ctrl(&mut app, 'q');
    render_until(&mut app, W, H, |b| contains(b, "cannot show image"));
    configure(&mut app, "[preview]\nimages = \"off\"\n");
    goto(&mut app, "ok.png");
    // Shown as a file: the hex view of the PNG signature.
    let buf = render_until(&mut app, W, H, |b| contains(b, "89 50 4E 47"));
    assert_eq!(halfblocks(&buf), 0);
}

/// A PNG with the given header and a token data chunk.
fn crafted_png(w: u32, h: u32) -> Vec<u8> {
    fn crc(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    // zlib stream of a few zero bytes: far fewer than the header promises.
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9c, 0x63, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn decode_limits_refuse_bombs_and_garbage() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n);
    // Claims 100000×100000: refused from the header.
    fs::write(p("huge.png"), crafted_png(100_000, 100_000)).unwrap();
    let t = Instant::now();
    let err = decode_limited(&p("huge.png")).unwrap_err();
    assert!(err.contains("too large"), "{err}");
    // Within the side limit but over the pixel budget.
    fs::write(p("wide.png"), crafted_png(MAX_DIMENSION, MAX_DIMENSION)).unwrap();
    assert!(
        decode_limited(&p("wide.png"))
            .unwrap_err()
            .contains("too large")
    );
    // Plausible header, data far too short.
    fs::write(p("short.png"), crafted_png(640, 480)).unwrap();
    assert!(decode_limited(&p("short.png")).is_err());
    assert!(
        t.elapsed() < Duration::from_secs(5),
        "limits are checked before decoding"
    );
    // Not an image at all, a truncated one, an empty one, an unsupported format.
    fs::write(p("text.png"), b"hello").unwrap();
    assert!(decode_limited(&p("text.png")).is_err());
    let mut good = Vec::new();
    png(&p("good.png"), 16, 16);
    good.extend_from_slice(&fs::read(p("good.png")).unwrap());
    fs::write(p("trunc.png"), &good[..good.len() / 2]).unwrap();
    assert!(decode_limited(&p("trunc.png")).is_err());
    fs::write(p("empty.png"), b"").unwrap();
    assert!(decode_limited(&p("empty.png")).is_err());
    fs::write(p("x.tiff"), b"II*\0\x08\0\0\0").unwrap();
    assert!(decode_limited(&p("x.tiff")).is_err());
    assert!(!is_image(&p("x.tiff")) && is_image(&p("A.JPG")) && is_image(&p("b.webp")));
}

#[test]
fn decodes_every_supported_format_and_scales_big_ones() {
    let dir = tempfile::tempdir().unwrap();
    let img: RgbaImage = ImageBuffer::from_pixel(20, 10, Rgba([10, 200, 30, 255]));
    for name in ["a.png", "a.jpg", "a.gif", "a.webp", "a.bmp"] {
        let path = dir.path().join(name);
        image::DynamicImage::ImageRgba8(img.clone())
            .to_rgb8()
            .save(&path)
            .unwrap();
        let (decoded, info) = decode_limited(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((info.width, info.height), (20, 10), "{name}");
        assert_eq!((decoded.width(), decoded.height()), (20, 10), "{name}");
    }
    // An animated GIF: the first frame.
    {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame};
        let path = dir.path().join("anim.gif");
        let mut enc = GifEncoder::new(fs::File::create(&path).unwrap());
        for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            let frame = Frame::from_parts(
                ImageBuffer::from_pixel(4, 4, Rgba(color)),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            enc.encode_frame(frame).unwrap();
        }
        drop(enc);
        let (decoded, info) = decode_limited(&path).unwrap();
        assert_eq!(info.format, "GIF");
        let px = decoded.to_rgba8().get_pixel(0, 0).0;
        assert!(px[0] > 200 && px[2] < 50, "first frame is red: {px:?}");
    }
    // Wider than MAX_KEPT: kept scaled down, the reported size is the original.
    let path = dir.path().join("wide.png");
    png(&path, MAX_KEPT * 2 + 2, 4);
    let (decoded, info) = decode_limited(&path).unwrap();
    assert_eq!(info.width, MAX_KEPT * 2 + 2);
    assert!(decoded.width() <= MAX_KEPT);
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=trunk",
        ])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

fn repo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("kept.txt"), "a\n").unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "a\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "init"]);
    fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    fs::write(root.join("new.txt"), "n\n").unwrap();
    tmp
}

#[test]
fn git_column_marks_and_branch() {
    if !git_available() {
        eprintln!("git not installed; skipped");
        return;
    }
    let repo = repo();
    let mut app = app(repo.path(), repo.path());
    let buf = render_until(&mut app, W, H, |b| {
        contains(b, "(trunk)") && contains(b, "??")
    });
    let row = |name: &str| lines(&buf).into_iter().find(|l| l.contains(name)).unwrap();
    assert!(row("new.txt").contains("??"), "{}", row("new.txt"));
    assert!(row("src").contains(" M"), "{}", row("src"));
    assert!(!row("kept.txt").contains("??") && !row("kept.txt").contains(" M"));
    assert!(lines(&buf)[1].contains("Gi"));

    // Staging is picked up on refresh (Ctrl+R).
    git(repo.path(), &["add", "src/lib.rs"]);
    ctrl(&mut app, 'r');
    let buf = render_until(&mut app, W, H, |b| {
        lines(b)
            .iter()
            .any(|l| l.contains("src") && l.contains("M "))
    });
    drop(buf);

    // Brief view: a mark after the name.
    ctrl(&mut app, '1');
    let buf = render_until(&mut app, W, H, |b| contains(b, "new.txt"));
    let row = lines(&buf)
        .into_iter()
        .find(|l| l.contains("new.txt"))
        .unwrap();
    assert!(row.contains('?'), "{row}");

    // Switched off: no column, no branch.
    configure(&mut app, "[panel]\ngit_status = false\n");
    ctrl(&mut app, '2');
    let buf = render(&mut app, W, H);
    assert!(
        !contains(&buf, "(trunk)") && !contains(&buf, "??"),
        "{}",
        dump(&buf)
    );
}

#[test]
fn no_git_column_outside_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    populate(dir.path(), &["a.txt"]);
    let mut app = app(dir.path(), dir.path());
    for _ in 0..40 {
        app.handle_event(AppEvent::Tick(Instant::now()));
        std::thread::sleep(Duration::from_millis(5));
    }
    let buf = render(&mut app, W, H);
    assert!(!lines(&buf)[1].contains("Gi"), "{}", lines(&buf)[1]);
}

/// Every feature on at once, at sizes down to 1×1: nothing panics.
#[test]
fn small_sizes_with_previews_and_git() {
    let repo = if git_available() {
        repo()
    } else {
        tempfile::tempdir().unwrap()
    };
    let dir = repo.path();
    fs::write(dir.join("main.rs"), RUST).unwrap();
    png(&dir.join("pic.png"), 40, 20);
    let mut app = app(dir, dir);
    configure(&mut app, "[preview]\nimages = \"halfblocks\"\n");
    ctrl(&mut app, 'q');
    let sizes = [
        (80, 24),
        (30, 8),
        (12, 4),
        (5, 3),
        (2, 2),
        (1, 1),
        (0, 0),
        (200, 3),
        (3, 60),
    ];
    for name in ["pic.png", "main.rs", "src"] {
        if !dir.join(name).exists() {
            continue;
        }
        goto(&mut app, name);
        for _ in 0..3 {
            for (w, h) in sizes {
                app.handle_event(AppEvent::Tick(Instant::now()));
                render(&mut app, w, h);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        for view in ['1', '2', '3', '4'] {
            ctrl(&mut app, view);
            for (w, h) in sizes {
                render(&mut app, w, h);
            }
        }
    }
    goto(&mut app, "main.rs");
    ctrl(&mut app, 'q');
    fkey(&mut app, 3, NONE);
    for (w, h) in sizes {
        app.handle_event(AppEvent::Tick(Instant::now()));
        render(&mut app, w, h);
        fkey(&mut app, 2, NONE);
        render(&mut app, w, h);
    }
}

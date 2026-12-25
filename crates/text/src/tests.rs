use super::*;

fn style(size: f32) -> Style {
    Style {
        family: "Segoe UI".into(),
        size,
        weight: 600.0,
        wide: 1.0,
        italic: false,
        spacing: 0.0,
        words: 0.0,
        line: 1.3,
        whole: false,
    }
}

fn lines(width: f32) -> Lines {
    Lines { width, ..Lines::default() }
}

fn room(id: u32, size: [f32; 2]) -> Room {
    Room { id, size, blank: false, by: 0 }
}

/// What stands in each line.
fn read(b: &Block, text: &str) -> Vec<String> {
    let mut lines = vec![String::new(); b.lines as usize];
    let mut order: Vec<&Letter> = b.letters.iter().collect();
    order.sort_by_key(|l| l.text().start);
    for l in order {
        lines[l.line as usize].push_str(&text[l.text()]);
    }
    lines.iter().map(|l| l.trim().to_string()).collect()
}

fn words_of(block: &Block) -> Vec<u32> {
    let mut seen: Vec<(u32, u32)> =
        block.letters.iter().filter(|l| l.kind != Kind::Space).map(|l| (l.number, l.word)).collect();
    seen.sort_unstable();
    seen.into_iter().map(|s| s.1).collect()
}

#[test]
fn letters_are_counted_as_a_reader_does() {
    let mut f = Fonts::new();
    let b = f.lay(
        &[Piece::Text("Привет, 👨‍👩‍👧‍👦! ", 0), Piece::Room(room(7, [20.0, 20.0])), Piece::Text(" ok", 0)],
        &[style(20.0)],
        &lines(1000.0),
    );
    assert_eq!((b.lines, b.count, b.words), (1, 12, 4));
    assert_eq!(words_of(&b), [0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 3]);
    let room = b.letters.iter().find(|l| l.kind == Kind::Room(7)).unwrap();
    assert_eq!(room.size, [20.0, 20.0]);
    assert!(!b.rtl && !b.cut);
}

#[test]
fn long_texts_wrap_and_can_be_cut() {
    let mut f = Fonts::new();
    let text = "Длинное сообщение, которое не влезает в две строки и поэтому обрезается";
    let all = f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &lines(200.0));
    assert!(all.lines > 2 && all.size[0] <= 200.0, "{:?}", all.size);
    let cut = f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &Lines { most: 2, ..lines(200.0) });
    assert_eq!(cut.lines, 2);
    assert!(cut.cut && cut.count < all.count);
    let one = f.lay(&[Piece::Text("Неразрывноесловобезпробеловкотороеоченьдлинное", 0)], &[style(20.0)], &lines(120.0));
    assert!(one.lines > 1 && one.size[0] <= 121.0);
}

#[test]
fn even_lines_leave_no_word_alone() {
    let mut f = Fonts::new();
    let long = |b: &Block| b.ends().iter().map(|e| (e[1] - e[0]) as i32).collect::<Vec<_>>();
    let mut lay = |text: &str, width: f32, even: bool| {
        let even = if even { Even::All } else { Even::No };
        f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &Lines { even, ..lines(width) })
    };
    let text = "не спеши, у него ещё две дымовые остались";
    let (as_usual, even) = (lay(text, 345.0, false), lay(text, 345.0, true));
    assert_eq!((as_usual.lines, even.lines), (2, 2));
    let apart = |b: &Block| (long(b)[0] - long(b)[1]).abs();
    assert!(apart(&even) < 60 && apart(&as_usual) > 120, "{:?} {:?}", long(&as_usual), long(&even));
    assert!(even.size[0] < as_usual.size[0]);
    // A single line stays as it is, and no word is torn to make lines even.
    assert_eq!(lay("одна строка", 330.0, true).size, lay("одна строка", 330.0, false).size);
    let torn = lay("достопримечательность да", 235.0, true);
    assert_eq!((torn.lines, long(&torn)), (2, long(&lay("достопримечательность да", 235.0, false))));
}

#[test]
fn a_last_line_is_no_single_short_word() {
    let mut f = Fonts::new();
    let mut lay = |text: &str, even: Even| {
        read(&f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &Lines { even, ..lines(320.0) }), text)
    };
    let text = "сегодня играем до самого конца да";
    assert_eq!(lay(text, Even::No), ["сегодня играем до самого конца", "да"]);
    assert_eq!(lay(text, Even::Last), ["сегодня играем до", "самого конца да"]);
    // Only the line before it is shorter than it could be, where the others leave no choice.
    let text = "а помните, как он в прошлый раз сказал, что это легко?";
    let mut found = 0;
    // In a narrower place the word is no longer short.
    for width in (165..330).step_by(3) {
        let mut all = |even: Even| {
            read(&f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &Lines { even, ..lines(width as f32) }), text)
        };
        let (plain, last, even) = (all(Even::No), all(Even::Last), all(Even::All));
        assert_eq!((plain.len(), plain.len()), (last.len(), even.len()), "{width}");
        if plain.len() > 2 && plain.last().map(String::as_str) == Some("легко?") {
            found += 1;
            let words = |lines: &[String]| lines[lines.len() - 1].split(' ').count();
            assert!(words(&last) >= 2 && words(&even) >= 2, "{width}: {last:?} {even:?}");
        }
    }
    assert!(found >= 3, "{found}");
    // Neither can a word that must not be torn.
    let whole = [Style { whole: true, ..style(20.0) }];
    let text = "достопримечательности да";
    let long = f.lay(&[Piece::Text("достопримечательности", 0)], &whole, &lines(900.0)).size[0];
    let mut torn = |width: f32| {
        let l = Lines { even: Even::Last, ..lines(width) };
        read(&f.lay(&[Piece::Text(text, 0)], &whole, &l), text)
    };
    assert_eq!(torn(long + 3.0), ["достопримечательности", "да"]);
    assert_eq!(torn(40.0).last().map(String::as_str), Some("да"));
    let mut lay = |text: &str, even: Even| {
        read(&f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &Lines { even, ..lines(320.0) }), text)
    };
    // Two long words cannot be helped.
    let text = "достопримечательностииии да";
    assert_eq!(lay(text, Even::Last), lay(text, Even::No));
}

#[test]
fn amounts_and_short_words_do_not_stand_alone() {
    let mut f = Fonts::new();
    let mut widths = |text: &str, whole: bool, bad: &[&str]| {
        for width in (90..420).step_by(3) {
            let b = f.lay(&[Piece::Text(text, 0)], &[Style { whole, ..style(20.0) }], &lines(width as f32));
            let lines = read(&b, text);
            let torn = |l: &String| bad.iter().any(|b| l == b || l.ends_with(&format!(" {b}")));
            assert!(!lines.iter().any(torn), "{width}: {lines:?}");
            assert!(b.size[0] <= width as f32 + 0.5, "{width}: {lines:?}");
        }
    };
    widths("Super Chat · 1 000 ₽ спасибо за стрим", false, &["1", "1 000", "Chat"]);
    widths("Подписка · 7 мес. кто-то поздравил", false, &["7", "кто-"]);
    widths("СЕРЁЖА МИЧУРИН", false, &["СЕР", "МИЧ"]);
    // A name that would fit is not broken, and one that is longer than the line is.
    let text = "Валя в Астрале";
    let b = f.lay(&[Piece::Text(text, 0)], &[Style { whole: true, ..style(20.0) }], &lines(150.0));
    assert_eq!(read(&b, text), ["Валя в Астрале"]);
    let b = f.lay(&[Piece::Text(text, 0)], &[Style { whole: true, ..style(20.0) }], &lines(80.0));
    assert!(b.lines > 1 && b.size[0] <= 80.5, "{:?}", read(&b, text));
}

#[test]
fn a_word_is_not_torn_for_the_sake_of_a_short_one() {
    let mut f = Fonts::new();
    let text = "я вскрикнула, а кот ушел";
    let alone = f.lay(&[Piece::Text("вскрикнула,", 0)], &[style(20.0)], &lines(1000.0)).size[0];
    for even in [Even::No, Even::Last, Even::All] {
        for more in 1..60 {
            let b = f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &Lines { even, ..lines(alone + more as f32) });
            let lines = read(&b, text);
            assert!(lines.iter().any(|l| l.ends_with("вскрикнула,")), "{even:?} {more}: {lines:?}");
            // The other short word still stands with its neighbour.
            assert!(lines.iter().all(|l| !l.ends_with(" а")), "{even:?} {more}: {lines:?}");
        }
    }
}

#[test]
fn what_stands_before_a_name_stays_with_it() {
    let mut f = Fonts::new();
    let pieces = [
        Piece::Room(room(0, [20.0, 20.0])),
        Piece::Room(Room { blank: true, ..room(1, [6.0, 0.0]) }),
        Piece::Text("Валя в Астрале:", 0),
        Piece::Room(Room { blank: true, ..room(2, [6.0, 0.0]) }),
        Piece::Text("да", 1),
    ];
    let mut lay = |together: usize, width: f32| {
        let b = f.lay(&pieces, &[style(20.0), style(20.0)], &Lines { together, even: Even::All, ..lines(width) });
        read(&b, "\u{FFFC}\u{FFFC}Валя в Астрале:\u{FFFC}да")
    };
    assert_eq!(lay(0, 186.0), ["\u{FFFC}\u{FFFC}Валя", "в Астрале:\u{FFFC}да"]);
    let held = lay(3, 186.0);
    assert!(held[0].starts_with("\u{FFFC}\u{FFFC}Валя в Астрале:"), "{held:?}");
    assert_eq!((held.len(), held[1].trim_start_matches('\u{FFFC}')), (2, "да"));
}

#[test]
fn a_text_that_is_cut_shows_as_much_as_fits() {
    let mut f = Fonts::new();
    let s = style(20.0);
    let whole = f.lay(&[Piece::Text("СЕРЁЖА МИЧУРИН", 0)], std::slice::from_ref(&s), &lines(900.0)).size[0];
    assert_eq!(f.shortened("СЕРЁЖА МИЧУРИН", &s, whole + 1.0), None);
    let short = f.shortened("СЕРЁЖА МИЧУРИН", &s, whole - 20.0).unwrap();
    assert!(short.starts_with("СЕРЁЖА МИЧУ") && short.ends_with('…'), "{short}");
    assert_eq!(f.shortened("СЕРЁЖА МИЧУРИН", &s, whole * 0.55).unwrap(), "СЕРЁЖА…");
    assert_eq!(f.shortened("СЕРЁЖА", &s, 4.0).unwrap(), "…");
    // Whatever it is, it fits.
    for width in 20..160 {
        let short = f.shortened("Ледяной👨‍👩‍👧‍👦Палец בדיקה", &s, width as f32).unwrap();
        let b = f.lay(&[Piece::Text(&short, 0)], std::slice::from_ref(&s), &lines(900.0));
        assert!(b.size[0] <= width as f32 + 0.5 || short == "…", "{width} {short} {}", b.size[0]);
    }
}

#[test]
fn everything_in_a_line_has_one_middle() {
    let mut f = Fonts::new();
    for family in ["Segoe UI", "Bahnschrift", "Georgia", "Cascadia Mono", "Impact", "Comic Sans MS"] {
        for (size, line) in [(20.0, 1.3), (13.0, 1.0), (33.0, 1.55)] {
            let s = Style { family: family.into(), line, ..style(size) };
            let small = Style { size: size * 0.7, ..s.clone() };
            let pieces = [
                Piece::Text("Нос", 0),
                Piece::Room(room(0, [9.0, 8.0])),
                Piece::Room(room(1, [9.0, size * 2.0])),
                Piece::Text("漢 12:34", 1),
            ];
            let b = f.lay(&pieces, &[s.clone(), small], &lines(900.0));
            let capital = (f.capital(&s) * size).round();
            let base = b.letters[0].base;
            let middle = |l: &Letter| l.at[1] + l.size[1] / 2.0;
            for l in b.letters.iter().filter(|l| l.style == 0 && l.kind != Kind::Space) {
                assert!((middle(l) - (base - capital / 2.0)).abs() < 0.01, "{family} {size}: {l:?} {capital}");
            }
            // All letters stand on one line; its height is a whole number.
            assert!(b.letters.iter().all(|l| l.base == base) && b.size[1].fract() == 0.0 && base.fract() == 0.0);
            // Above the letters there is as much room as below their feet, but for one pixel.
            let alone = f.lay(&[Piece::Text("НОС", 0)], std::slice::from_ref(&s), &lines(900.0));
            let (above, below) = (alone.letters[0].base - capital, alone.size[1] - alone.letters[0].base);
            assert!((above - below).abs() <= 1.0, "{family} {size}: {above} {below}");
            assert_eq!(alone.size[1], (size * line).round());
            // The number is that of what is drawn.
            let g = &alone.glyphs[0];
            let drawn = -f.draw(g.face, g.id, 0, Look::Plain).unwrap().at[1] as f32;
            assert!((drawn - capital).abs() <= 1.0, "{family} {size}: {drawn} {capital}");
        }
    }
    // Lines are equally far from each other, whichever fonts are needed in them.
    let text = "раз два три 漢字 четыре 😀 пять шесть สวัสดี семь восемь девять десять";
    let b = f.lay(&[Piece::Text(text, 0)], &[Style { line: 1.27, ..style(17.0) }], &lines(120.0));
    let mut bases: Vec<f32> = b.letters.iter().map(|l| l.base).collect();
    bases.sort_by(f32::total_cmp);
    bases.dedup();
    assert!(bases.len() > 4 && bases.windows(2).all(|w| w[1] - w[0] == 22.0), "{bases:?}");
}

#[test]
fn lines_go_to_their_side() {
    let mut f = Fonts::new();
    let mut b = f.lay(&[Piece::Text("one two three four five six", 0)], &[style(20.0)], &lines(90.0));
    let before = b.size;
    b.align(300.0, Side::End);
    assert!(b.ends().iter().all(|e| (e[1] - 300.0).abs() < 0.1), "{:?}", b.ends());
    b.align(300.0, Side::Center);
    assert!(b.ends().iter().all(|e| ((e[0] + e[1]) / 2.0 - 150.0).abs() < 0.1), "{:?}", b.ends());
    assert_eq!(b.size, before);
    // Every glyph stays with its letter.
    for g in &b.glyphs {
        let l = &b.letters[g.letter as usize];
        assert!((g.at[0] - l.at[0]).abs() < 6.0, "{g:?} {l:?}");
    }
    let mut arabic = f.lay(&[Piece::Text("مرحبا", 0)], &[style(20.0)], &lines(300.0));
    assert!(arabic.rtl);
    arabic.align(300.0, Side::Start);
    assert!((arabic.ends()[0][1] - 300.0).abs() < 0.1);
}

#[test]
fn emoji_have_colours_and_letters_do_not() {
    let mut f = Fonts::new();
    let b = f.lay(&[Piece::Text("a❤️😀", 0)], &[style(24.0)], &lines(500.0));
    let pictures: Vec<Picture> =
        b.glyphs.iter().map(|g| f.draw(g.face, g.id, 0, Look::Plain).expect("a drawing")).collect();
    assert_eq!(pictures.iter().map(|p| p.colored).collect::<Vec<_>>(), [false, true, true]);
    for (g, plain) in b.glyphs.iter().zip(&pictures) {
        let wide = f.draw(g.face, g.id, 0, Look::Wide(16)).unwrap();
        assert!(!wide.colored);
        assert!((wide.size[0] as i32 - plain.size[0] as i32 - 4).abs() <= 2, "{:?} {:?}", wide.size, plain.size);
        let soft = f.draw(g.face, g.id, 0, Look::Soft(8, 48)).unwrap();
        assert_eq!(soft.zoom, 2);
        // Out of focus it lies in the same place.
        let middle = |p: &Picture, a: usize| p.at[a] as f32 + (p.size[a] * p.zoom) as f32 / 2.0;
        assert!((middle(&soft, 0) - middle(plain, 0)).abs() < 2.5);
        assert!((middle(&soft, 1) - middle(plain, 1)).abs() < 2.5);
    }
}

#[test]
fn every_sign_can_be_drawn() {
    let mut f = Fonts::new();
    for m in marks::MARKS {
        let own = f.sign(m, 32, true).unwrap_or_else(|| panic!("{}", m.name));
        assert_eq!(own.size[1], 32);
        assert!(own.bytes.as_chunks::<4>().0.iter().filter(|p| p[3] > 200).count() > 80, "{}", m.name);
        let plain = f.sign(m, 32, false).unwrap();
        assert_eq!(plain.bytes.len(), (plain.size[0] * plain.size[1]) as usize);
        assert!(plain.bytes.iter().any(|b| *b > 200), "{}", m.name);
    }
    assert_eq!(marks::find("sub-gifter").unwrap().name, "gifter");
    assert!(marks::find("no such thing").is_none());
}

/// Not a check: a picture to look at. `cargo test -p streamchat-text -- --ignored sheet`
#[test]
#[ignore = "writes a picture"]
fn sheet() {
    let mut f = Fonts::new();
    let (w, h) = (900usize, 560usize);
    let mut px = vec![[24u8, 24, 27]; w * h];
    let mut put = |p: &Picture, x: i32, y: i32, ink: [u8; 3], alpha: f32| {
        for (i, b) in p.bytes.chunks_exact(if p.colored { 4 } else { 1 }).enumerate() {
            let (cx, cy) = ((i as u32 % p.size[0]) as i32, (i as u32 / p.size[0]) as i32);
            for k in 0..(p.zoom * p.zoom) as i32 {
                let (tx, ty) = (
                    x + p.at[0] + cx * p.zoom as i32 + k % p.zoom as i32,
                    y + p.at[1] + cy * p.zoom as i32 + k / p.zoom as i32,
                );
                if tx < 0 || ty < 0 || tx >= w as i32 || ty >= h as i32 {
                    continue;
                }
                let to = &mut px[ty as usize * w + tx as usize];
                let (src, a) = if p.colored {
                    ([b[0], b[1], b[2]], f32::from(b[3]) / 255.0)
                } else {
                    (ink, f32::from(b[0]) / 255.0)
                };
                for c in 0..3 {
                    let s = f32::from(src[c]) * if p.colored { 1.0 } else { a };
                    to[c] = (s * alpha + f32::from(to[c]) * (1.0 - a * alpha)) as u8;
                }
            }
        }
    };
    let texts = [
        "OXOPOHA: Привет, чат! Hello — fi fl «ёлочки» 12:34 😀❤️ 👨‍👩‍👧‍👦 ★ ♪ → ツ",
        "Yuki: こんにちは、今日の配信も楽しみです 한국어 中文 สวัสดีครับ",
        "Omar: مرحبا بالجميع، كيف الحال؟ Twitch דוד שלום",
    ];
    let mut y = 6;
    for (n, size) in [18.0, 26.0, 40.0].into_iter().enumerate() {
        for t in texts {
            let b = f.lay(&[Piece::Text(t, 0)], &[style(size)], &lines(880.0));
            let looks: &[(Look, [u8; 3], f32)] = match n {
                1 => &[
                    (Look::Soft(0, 24), [0, 0, 0], 1.0),
                    (Look::Wide(16), [0, 0, 0], 1.0),
                    (Look::Plain, [255, 255, 255], 1.0),
                ],
                2 => &[(Look::Soft(16, 40), [0, 160, 255], 0.9), (Look::Plain, [255, 255, 255], 1.0)],
                _ => &[(Look::Plain, [240, 240, 240], 1.0)],
            };
            for (look, ink, alpha) in looks {
                for g in &b.glyphs {
                    let q = ((10.0 + g.at[0]) * 4.0).round() as i32;
                    if let Some(p) = f.draw(g.face, g.id, q.rem_euclid(4) as u8, *look) {
                        put(&p, q.div_euclid(4), y + g.at[1].round() as i32, *ink, *alpha);
                    }
                }
            }
            y += b.size[1] as i32 + 2;
        }
    }
    for (i, m) in marks::MARKS.iter().enumerate() {
        let x = 10 + i as i32 * 36;
        let p = f.sign(m, 30, true).unwrap();
        put(&p, x, y + 4, [255; 3], 1.0);
        let p = f.sign(m, 20, false).unwrap();
        put(&p, x, y + 46, [255, 200, 80], 1.0);
    }
    let out = std::env::var("OUT").unwrap_or_else(|_| "text-sheet.png".into());
    let mut e = png::Encoder::new(std::fs::File::create(out).unwrap(), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&px.concat()).unwrap();
}

#[test]
fn things_keep_their_order_whatever_the_language() {
    let mut f = Fonts::new();
    let pieces = [Piece::Room(room(1, [20.0, 20.0])), Piece::Text(" שלום", 0)];
    let place = |ltr| {
        let b = f.lay(&pieces, &[style(20.0)], &Lines { ltr, ..lines(400.0) });
        b.letters.iter().find(|l| l.kind == Kind::Room(1)).unwrap().at[0]
    };
    let [auto, ltr] = [false, true].map(place);
    assert!(ltr == 0.0 && auto > 20.0, "{ltr} {auto}");
}

#[cfg(windows)]
#[test]
fn names_of_family_members_are_understood() {
    let mut f = Fonts::new();
    let member = |family: &str, weight, width| Member { family: family.into(), weight, width };
    assert_eq!(f.member("Segoe UI"), member("Segoe UI", None, None));
    assert_eq!(f.member("Segoe UI Black"), member("Segoe UI", Some(900.0), None));
    assert_eq!(f.member("Bahnschrift SemiBold Condensed"), member("Bahnschrift", Some(600.0), Some(0.75)));
    assert_eq!(f.member("No Such Font Black"), member("No Such Font Black", None, None));
    assert_eq!(f.member("No Such Font, Segoe UI Black, Arial"), member("Segoe UI", Some(900.0), None));
    assert_eq!(f.member(" No Such Font , None Either"), member("No Such Font", None, None));
    assert_eq!(f.member(""), member("", None, None));
    // The same letters, and wider ones.
    let wide = |f: &mut Fonts, name: &str| {
        f.lay(&[Piece::Text("мама", 0)], &[Style { family: name.into(), ..style(20.0) }], &lines(400.0)).size[0]
    };
    assert!(wide(&mut f, "Segoe UI Black") > wide(&mut f, "Segoe UI") * 1.05);
    // Narrow by its name and by the setting, if the font can do that.
    let mut stretched = |name: &str, by: f32| {
        f.lay(&[Piece::Text("мама", 0)], &[Style { family: name.into(), wide: by, ..style(20.0) }], &lines(400.0)).size
            [0]
    };
    let normal = stretched("Bahnschrift", 1.0);
    assert!(stretched("Bahnschrift", 0.75) < normal * 0.9);
    assert_eq!(stretched("Bahnschrift", 0.75), stretched("Bahnschrift Condensed", 1.0));
}

#[test]
fn a_font_that_was_put_away_is_the_same_when_it_comes_back() {
    let mut f = Fonts::new();
    let mut say = |text: &str| f.lay(&[Piece::Text(text, 0)], &[style(20.0)], &lines(400.0)).glyphs[0].face;
    let first = say("漢字");
    // The library forgets files that have not been used for a while.
    for _ in 0..300 {
        say("abc");
    }
    assert_eq!(say("漢字"), first);
}

#[test]
fn letters_wider_than_all_the_room_there_is() {
    let mut f = Fonts::new();
    for text in ["ШШШi", "Ш Ш i", "ШШШШШШi\nШ i"] {
        for even in [Even::Last, Even::All] {
            for width in [8.0, 40.0, 90.0] {
                let b = f.lay(&[Piece::Text(text, 0)], &[style(100.0)], &Lines { even, ..lines(width) });
                assert!(b.lines > 1);
            }
        }
    }
}

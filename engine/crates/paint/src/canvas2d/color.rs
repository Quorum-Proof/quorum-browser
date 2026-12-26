//! CSS color parsing and Canvas 2D canonical serialization.

use anvil_types::Color;

/// Parses a CSS color string for Canvas 2D (`fillStyle`, `strokeStyle`, `shadowColor`, `addColorStop`).
pub fn parse_css_color(input: &str) -> Option<Color> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some(open) = s.find('(') {
        if !s.ends_with(')') {
            return None;
        }
        let fn_name = s[..open].trim().to_ascii_lowercase();
        let inner = &s[open + 1..s.len() - 1];
        return match fn_name.as_str() {
            "rgb" | "rgba" => parse_rgb(inner),
            "hsl" | "hsla" => parse_hsl(inner),
            "hwb" => parse_hwb(inner),
            _ => None,
        };
    }
    let lower = s.to_ascii_lowercase();
    if lower == "transparent" {
        return Some(Color::TRANSPARENT);
    }
    if lower == "currentcolor" {
        return Some(Color::BLACK);
    }
    named_color(&lower).map(|(r, g, b)| Color { r, g, b, a: 255 })
}

/// Serializes a color per HTML Canvas 2D spec: `#rrggbb` when opaque, `rgba(r, g, b, a)` otherwise.
pub fn serialize_canvas_color(c: Color) -> String {
    if c.a == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        let a = c.a as f64 / 255.0;
        let a_str = if c.a == 0 {
            "0".to_string()
        } else {
            let s = format!("{a:.6}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, a_str)
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_pair(a: u8, b: u8) -> Option<u8> {
    Some((hex_nibble(a)? << 4) | hex_nibble(b)?)
}

fn parse_hex(hex: &str) -> Option<Color> {
    let b = hex.as_bytes();
    match b.len() {
        3 => Some(Color {
            r: hex_nibble(b[0])? * 17,
            g: hex_nibble(b[1])? * 17,
            b: hex_nibble(b[2])? * 17,
            a: 255,
        }),
        4 => Some(Color {
            r: hex_nibble(b[0])? * 17,
            g: hex_nibble(b[1])? * 17,
            b: hex_nibble(b[2])? * 17,
            a: hex_nibble(b[3])? * 17,
        }),
        6 => Some(Color {
            r: hex_pair(b[0], b[1])?,
            g: hex_pair(b[2], b[3])?,
            b: hex_pair(b[4], b[5])?,
            a: 255,
        }),
        8 => Some(Color {
            r: hex_pair(b[0], b[1])?,
            g: hex_pair(b[2], b[3])?,
            b: hex_pair(b[4], b[5])?,
            a: hex_pair(b[6], b[7])?,
        }),
        _ => None,
    }
}

fn split_func_args(inner: &str) -> Option<(Vec<&str>, Option<&str>)> {
    let trimmed = inner.trim();
    if trimmed.contains(',') {
        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if parts.len() == 3 {
            Some((parts, None))
        } else if parts.len() == 4 {
            Some((parts[..3].to_vec(), Some(parts[3])))
        } else {
            None
        }
    } else if let Some((lhs, rhs)) = trimmed.split_once('/') {
        let parts: Vec<&str> = lhs.split_whitespace().collect();
        let alpha = rhs.trim();
        if parts.len() == 3 && !alpha.is_empty() && !alpha.contains(char::is_whitespace) {
            Some((parts, Some(alpha)))
        } else {
            None
        }
    } else {
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() == 3 {
            Some((parts, None))
        } else {
            None
        }
    }
}

fn parse_alpha(tok: &str) -> Option<u8> {
    if tok.eq_ignore_ascii_case("none") {
        return Some(0);
    }
    let f = if let Some(pct) = tok.strip_suffix('%') {
        pct.parse::<f32>().ok()? / 100.0
    } else {
        tok.parse::<f32>().ok()?
    };
    if !f.is_finite() {
        return None;
    }
    Some((f.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn parse_rgb_chan(tok: &str) -> Option<u8> {
    if tok.eq_ignore_ascii_case("none") {
        return Some(0);
    }
    let f = if let Some(pct) = tok.strip_suffix('%') {
        pct.parse::<f32>().ok()? * 2.55
    } else {
        tok.parse::<f32>().ok()?
    };
    if !f.is_finite() {
        return None;
    }
    Some(f.round().clamp(0.0, 255.0) as u8)
}

fn parse_rgb(inner: &str) -> Option<Color> {
    let (parts, alpha) = split_func_args(inner)?;
    let r = parse_rgb_chan(parts[0])?;
    let g = parse_rgb_chan(parts[1])?;
    let b = parse_rgb_chan(parts[2])?;
    let a = match alpha {
        Some(t) => parse_alpha(t)?,
        None => 255,
    };
    Some(Color { r, g, b, a })
}

fn parse_angle_deg(tok: &str) -> Option<f32> {
    if tok.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    let lower = tok.to_ascii_lowercase();
    let deg = if let Some(v) = lower.strip_suffix("deg") {
        v.parse::<f32>().ok()?
    } else if let Some(v) = lower.strip_suffix("rad") {
        v.parse::<f32>().ok()?.to_degrees()
    } else if let Some(v) = lower.strip_suffix("grad") {
        v.parse::<f32>().ok()? * 0.9
    } else if let Some(v) = lower.strip_suffix("turn") {
        v.parse::<f32>().ok()? * 360.0
    } else {
        lower.parse::<f32>().ok()?
    };
    deg.is_finite().then_some(deg)
}

fn parse_pct_0_1(tok: &str) -> Option<f32> {
    if tok.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    let v = if let Some(p) = tok.strip_suffix('%') {
        p.parse::<f32>().ok()? / 100.0
    } else {
        tok.parse::<f32>().ok()? / 100.0
    };
    v.is_finite().then_some(v)
}

fn hsl_to_rgb(h_deg: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let h = h_deg.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (
        ((r + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn parse_hsl(inner: &str) -> Option<Color> {
    let (parts, alpha) = split_func_args(inner)?;
    let h = parse_angle_deg(parts[0])?;
    let s = parse_pct_0_1(parts[1])?;
    let l = parse_pct_0_1(parts[2])?;
    let (r, g, b) = hsl_to_rgb(h, s, l);
    let a = match alpha {
        Some(t) => parse_alpha(t)?,
        None => 255,
    };
    Some(Color { r, g, b, a })
}

fn parse_hwb(inner: &str) -> Option<Color> {
    let (parts, alpha) = split_func_args(inner)?;
    let h = parse_angle_deg(parts[0])?;
    let w = parse_pct_0_1(parts[1])?.max(0.0);
    let bl = parse_pct_0_1(parts[2])?.max(0.0);
    let (r, g, b) = if w + bl >= 1.0 {
        let gray = ((w / (w + bl)).clamp(0.0, 1.0) * 255.0).round() as u8;
        (gray, gray, gray)
    } else {
        let (hr, hg, hb) = hsl_to_rgb(h, 1.0, 0.5);
        let scale = 1.0 - w - bl;
        (
            (((hr as f32 / 255.0) * scale + w).clamp(0.0, 1.0) * 255.0).round() as u8,
            (((hg as f32 / 255.0) * scale + w).clamp(0.0, 1.0) * 255.0).round() as u8,
            (((hb as f32 / 255.0) * scale + w).clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    };
    let a = match alpha {
        Some(t) => parse_alpha(t)?,
        None => 255,
    };
    Some(Color { r, g, b, a })
}

fn named_color(name: &str) -> Option<(u8, u8, u8)> {
    const TABLE: &[(&str, u32)] = &[
        ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff),
        ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff), ("beige", 0xf5f5dc),
        ("bisque", 0xffe4c4), ("black", 0x000000), ("blanchedalmond", 0xffebcd),
        ("blue", 0x0000ff), ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a),
        ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00),
        ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed),
        ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c), ("cyan", 0x00ffff),
        ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b),
        ("darkgray", 0xa9a9a9), ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9),
        ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f),
        ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000),
        ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f), ("darkslateblue", 0x483d8b),
        ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1),
        ("darkviolet", 0x9400d3), ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff),
        ("dimgray", 0x696969), ("dimgrey", 0x696969), ("dodgerblue", 0x1e90ff),
        ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22),
        ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc), ("ghostwhite", 0xf8f8ff),
        ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080),
        ("green", 0x008000), ("greenyellow", 0xadff2f), ("grey", 0x808080),
        ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
        ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c),
        ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5), ("lawngreen", 0x7cfc00),
        ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6), ("lightcoral", 0xf08080),
        ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3),
        ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1),
        ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa),
        ("lightslategray", 0x778899), ("lightslategrey", 0x778899), ("lightsteelblue", 0xb0c4de),
        ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32),
        ("linen", 0xfaf0e6), ("magenta", 0xff00ff), ("maroon", 0x800000),
        ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3),
        ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee),
        ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc), ("mediumvioletred", 0xc71585),
        ("midnightblue", 0x191970), ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1),
        ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead), ("navy", 0x000080),
        ("oldlace", 0xfdf5e6), ("olive", 0x808000), ("olivedrab", 0x6b8e23),
        ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6),
        ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee),
        ("palevioletred", 0xdb7093), ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9),
        ("peru", 0xcd853f), ("pink", 0xffc0cb), ("plum", 0xdda0dd),
        ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399),
        ("red", 0xff0000), ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1),
        ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072), ("sandybrown", 0xf4a460),
        ("seagreen", 0x2e8b57), ("seashell", 0xfff5ee), ("sienna", 0xa0522d),
        ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd),
        ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa),
        ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4), ("tan", 0xd2b48c),
        ("teal", 0x008080), ("thistle", 0xd8bfd8), ("tomato", 0xff6347),
        ("turquoise", 0x40e0d0), ("violet", 0xee82ee), ("wheat", 0xf5deb3),
        ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00),
        ("yellowgreen", 0x9acd32),
    ];
    TABLE
        .binary_search_by_key(&name, |&(k, _)| k)
        .ok()
        .map(|i| {
            let v = TABLE[i].1;
            (((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8)
        })
}

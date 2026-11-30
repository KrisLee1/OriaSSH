// Agent icons are small, self-contained drawings rendered as images, never inline markup.
use quick_xml::{
    events::{BytesStart, Event},
    Reader,
};

pub const MAX_BYTES: usize = 32 * 1024;
const INVALID: &str = "invalid_agent_icon";

fn element(tag: &BytesStart<'_>, root: bool) -> bool {
    let name = tag.name();
    if root {
        if name.as_ref() != "svg" {
            return false;
        }
    } else if !matches!(
        name.as_ref(),
        "g" | "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
            | "title"
            | "desc"
            | "defs"
            | "linearGradient"
            | "radialGradient"
            | "stop"
    ) {
        return false;
    }
    let mut namespace = false;
    for a in tag.attributes() {
        let Ok(a) = a else { return false };
        let value = a.value.as_ref();
        let ok = match a.key.as_ref() {
            "xmlns" => {
                namespace = root && value == "http://www.w3.org/2000/svg";
                namespace
            }
            "fill" | "stroke" | "color" | "stop-color" => {
                // Paint servers can refer only to named gradients within this drawing.
                if let Some(id) = value
                    .strip_prefix("url(#")
                    .and_then(|s| s.strip_suffix(')'))
                {
                    !id.is_empty()
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                } else if let Some(rgb) = ["rgb(", "rgba(", "hsl(", "hsla("]
                    .iter()
                    .find_map(|p| value.strip_prefix(p))
                    .and_then(|v| v.strip_suffix(')'))
                {
                    rgb.bytes()
                        .all(|b| b.is_ascii_digit() || b" ,.%-/+".contains(&b))
                } else {
                    value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'#')
                }
            }
            "id"
            | "viewBox"
            | "width"
            | "height"
            | "x"
            | "y"
            | "x1"
            | "y1"
            | "x2"
            | "y2"
            | "cx"
            | "cy"
            | "r"
            | "rx"
            | "ry"
            | "fx"
            | "fy"
            | "d"
            | "points"
            | "transform"
            | "opacity"
            | "fill-opacity"
            | "fill-rule"
            | "stroke-opacity"
            | "stroke-width"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "stroke-miterlimit"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "gradientUnits"
            | "gradientTransform"
            | "spreadMethod"
            | "offset"
            | "stop-opacity"
            | "preserveAspectRatio"
            | "version" => value.bytes().all(|b| {
                b.is_ascii_alphanumeric() || b.is_ascii_whitespace() || b".,%+-_()".contains(&b)
            }),
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    !root || namespace
}

pub(super) fn validate(svg: &str) -> Result<(), String> {
    if svg.len() > MAX_BYTES
        || !svg.trim_start().starts_with("<svg")
        || !svg.trim_end().ends_with("</svg>")
        || svg
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(INVALID.into());
    }
    let mut reader = Reader::from_str(svg);
    reader.config_mut().check_comments = true;
    let (mut depth, mut count) = (0usize, 0usize);
    loop {
        let event = reader.read_event().map_err(|_| INVALID)?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                if (depth == 0 && count > 0)
                    || depth >= 24
                    || count >= 256
                    || !element(tag, depth == 0)
                {
                    return Err(INVALID.into());
                }
                count += 1;
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or(INVALID)?,
            Event::Text(t) if depth > 0 || t.as_ref().trim().is_empty() => {}
            Event::Comment(_) => {}
            Event::Eof if depth == 0 && count > 0 => return Ok(()),
            _ => return Err(INVALID.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_drawings_and_rejects_nonlocal_or_active_content() {
        let source = |body: &str| {
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>"#)
        };
        assert!(validate(&source(r##"<defs><linearGradient id="ink"><stop offset="1" stop-color="#aaa"/></linearGradient></defs><path fill="url(#ink)" d="M0 0h24v24z"/>"##)).is_ok());
        for bad in [
            r#"<path onload="alert(1)"/>"#,
            r#"<path fill="url(https://example.org)"/>"#,
            "<script/>",
            "<foreignObject/>",
            "<image/>",
            "<g>",
            "<!DOCTYPE svg>",
            "<svg/>",
        ] {
            assert!(validate(&source(bad)).is_err());
        }
        assert!(validate(&(source("") + &source(""))).is_err());
    }
}

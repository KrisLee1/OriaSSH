use serde_json::{json, Value};

pub const TEMPLATE: &str = include_str!("../../../../src/components/theme/cli-template.json");
const CONTRACT: &str = include_str!("../../../../src/components/theme/cli-contract.json");

fn role(path: &str) -> String {
    let parts: Vec<_> = path.split('.').collect();
    let name = match parts.as_slice() {
        ["color", "fg"] => "Default text and icon color",
        ["color", "bg"] => "Application background",
        ["color", "ring"] => "Keyboard-focus indicator color",
        ["color", "scrim"] => "Backdrop behind a modal",
        ["color", "input"] => "Form input border color",
        ["color", "chart", index] => return format!("Chart series {index}"),
        ["color", role, states @ ..] => {
            let surface = match *role {
                "surface" if states.contains(&"raised") => "raised cards and panels",
                "surface" => "cards and content panels",
                "overlay" => "floating menus and dialogs",
                "primary" => "primary actions",
                "secondary" => "secondary actions",
                "muted" => "subdued surfaces",
                "accent" => "highlighted items",
                "danger" => "destructive actions and errors",
                "success" => "successful states",
                "warning" => "warnings",
                "info" => "informational notices",
                "border" => "component boundaries",
                "selection" => "selected content",
                _ => role,
            };
            let purpose = if states.contains(&"fg") {
                "Text and icons on"
            } else if states.contains(&"hover") {
                "Hovered background for"
            } else if states.contains(&"active") {
                "Pressed background for"
            } else if *role == "border" {
                "Stroke for"
            } else {
                "Background for"
            };
            return format!(
                "{purpose} {surface}{}.",
                if states.contains(&"strong") {
                    " with stronger contrast"
                } else {
                    ""
                }
            );
        }
        ["font", "weight", step] => return format!("Font weight for the {step} typography step."),
        ["font", family] => return format!("Ordered fallback fonts for {family} text."),
        ["control", "height", size] => {
            return format!("Height of {size} buttons and form controls.")
        }
        ["border", "width", step] => return format!("Stroke width for {step} component borders."),
        ["ring", "offset"] => "Gap between keyboard focus ring and component",
        ["ring", "width"] => "Keyboard focus ring thickness",
        ["shadow", step] => return format!("Shadow layers for the {step} elevation style."),
        ["opacity", kind] => return format!("Opacity of {kind} elements."),
        ["blur", step] => return format!("Blur radius applied to the element at the {step} step."),
        ["backdrop", "blur", step] => {
            return format!("Blur radius behind translucent elements at the {step} step.")
        }
        ["gradient", kind] => return format!("Optional gradient paint for the {kind} surface."),
        ["pattern", kind] => {
            return format!("Optional ordered texture layers on the {kind} surface.")
        }
        ["duration", step] => return format!("Transition length for {step} motion."),
        ["ease", kind] => return format!("Acceleration curve for {kind} motion."),
        ["space"] => "Base spacing unit for layout",
        ["radius"] => "Base corner radius for derived radius sizes",
        ["text", size] => return format!("Font size for the {size} typography step"),
        ["leading", step] => return format!("Line height for {step} text"),
        ["tracking", step] => return format!("Letter spacing for {step} text"),
        ["control", "padding", "x", size] => {
            return format!("Horizontal padding of {size} controls")
        }
        ["backdrop", "saturate"] => "Saturation of content behind translucent surfaces",
        _ => return path.replace('.', " "),
    };
    name.into()
}

pub fn tokens(path: Option<&str>) -> Result<Value, String> {
    let theme: Value = serde_json::from_str(TEMPLATE).expect("embedded theme");
    let contract: Value = serde_json::from_str(CONTRACT).expect("embedded contract");
    let entry = |key: &str, spec: &Value| {
        let format = match spec["type"].as_str().unwrap() {
            "color" => "Static CSS color string such as #3178a0 or oklch(65% 0.12 220).",
            "fontFamily" => "Non-empty array of font family names.",
            "fontWeight" => "String: normal, bold, or 100 to 900 in steps of 100.",
            "number" => "Finite JSON number within the listed bounds.",
            "dimension" => "CSS dimension string such as 8px, 0.5rem or 0.",
            "duration" => "CSS time string in ms or s.",
            "shadow" => "Array of layers with x, y, blur, spread, color and optional inset.",
            "gradient" => "Gradient object with type and at least two color stops. Linear gradients require a numeric angle.",
            "pattern" => "Array of 1–8 dot, stripe, grid or noise layers.",
            "cubicBezier" => "Array of four finite control-point numbers.",
            _ => unreachable!(),
        };
        let example = match spec["type"].as_str() {
            Some("gradient") => {
                json!({"type":"linear","angle":135,"stops":[{"color":"#16222a"},{"color":"#31526b"}]})
            }
            Some("pattern") => {
                json!([{"type":"dot","spacing":"8px","radius":"1px","color":"#8796a5"}])
            }
            _ => theme["modes"]["light"][key].clone(),
        };
        let mut item = spec.clone();
        item["path"] = json!(key);
        item["usage"] = json!(role(key));
        item["format"] = json!(format);
        item["example"] = example;
        item
    };
    if let Some(key) = path {
        return contract
            .get(key)
            .map(|spec| json!({"status":"ok","token":entry(key,spec)}))
            .ok_or_else(|| "unknown_theme_token".into());
    }
    let items: Vec<_> = contract
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, spec)| entry(key, spec))
        .collect();
    Ok(json!({"status":"ok","contract":theme["contract"],"modes":["light","dark"],"items":items}))
}

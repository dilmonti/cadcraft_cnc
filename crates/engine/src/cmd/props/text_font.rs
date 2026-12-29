//! `textFont`: the font of dimension text, given by name to `dimstyle`, `dimstyle.overrides`,
//! `dimoverride` and `properties.set`. Drawings keep a dimension's font in its text style
//! (DIMTXSTY), so the font picks the text style that differs from the one in use only in it,
//! made when there is none.

use cadcraft_doc::{DimStyle, Drawing, EntityKind, TextStyle};
use serde_json::{Value, json};

use crate::cmd::{bad, targets};
use crate::properties::{font_family, regular_font_file};
use crate::{Result, Session};

const KEY: &str = "textFont";

/// `p` for dimensions whose text style is `like`: its `textFont`, if it has one, replaced by the
/// `textStyle` with that font. A text style `p` names itself is the one that is matched.
pub(in crate::cmd) fn resolve(s: &mut Session, cmd: &str, p: &Value, like: &str) -> Result<Value> {
    let mut out = p.clone();
    let Some(fields) = out.as_object_mut() else { return Ok(out) };
    let Some(font) = fields.remove(KEY).filter(|v| !v.is_null()) else { return Ok(out) };
    let name = font.as_str().map(str::trim).filter(|f| !f.is_empty()).ok_or_else(|| bad(cmd, "`textFont` must be the name of a font"))?;
    let file = regular_font_file(name).ok_or_else(|| bad(cmd, format!("the font `{name}` is not installed")))?;
    let is_style = |k: &str| DimStyle::field_name(k) == Some("textStyle");
    let given = fields.iter().find(|(k, _)| is_style(k)).and_then(|(_, v)| v.as_str()).map(str::to_string);
    fields.retain(|k, _| !is_style(k));
    let style = style_with_font(s, given.as_deref().unwrap_or(like), &file)?;
    fields.insert("textStyle".into(), json!(style));
    Ok(out)
}

/// [`resolve`] for the dimensions `p` names: `p` as it is when there is none.
pub(super) fn resolve_for_targets(s: &mut Session, cmd: &str, p: &Value) -> Result<Value> {
    if p.get(KEY).is_none_or(Value::is_null) {
        return Ok(p.clone());
    }
    let d = s.doc()?;
    let like = targets(s, p)?.into_iter().find_map(|h| match &d.entity(h)?.kind {
        EntityKind::Dimension(dm) => Some(d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides).text_style),
        _ => None,
    });
    match like {
        Some(like) => resolve(s, cmd, p, &like),
        None => Ok(p.clone()),
    }
}

/// The name of the text style that is `like` with the font `file`.
fn style_with_font(s: &mut Session, like: &str, file: &str) -> Result<String> {
    let d = s.doc()?;
    let base = d.text_style(like).cloned().unwrap_or_default();
    if font_family(&base.font) == font_family(file) {
        return Ok(base.name);
    }
    let wanted = TextStyle { font: file.to_string(), big_font: String::new(), vertical: false, ..base };
    // The height last used is no setting of the style.
    let same = |t: &&TextStyle| {
        let t = TextStyle { name: wanted.name.clone(), font: wanted.font.clone(), last_height: wanted.last_height, ..(*t).clone() };
        t == wanted
    };
    if let Some(t) = d.text_styles.iter().filter(|t| font_family(&t.font) == font_family(file)).find(same) {
        return Ok(t.name.clone());
    }
    let name = free_name(d, &font_family(file));
    s.doc_mut()?.text_styles.push(TextStyle { name: name.clone(), ..wanted });
    Ok(name)
}

/// `base`, or with a number after it when a text style has that name.
fn free_name(d: &Drawing, base: &str) -> String {
    let numbered = (2..).map(|n| format!("{base} {n}"));
    std::iter::once(base.to_string()).chain(numbered).find(|n| d.text_style(n).is_none()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font this machine has, besides the built-in one.
    fn installed() -> Option<String> {
        crate::properties::basic_fonts().into_iter().nth(1)
    }

    #[test]
    fn a_font_changes_one_dimension_or_its_style_and_keeps_the_text_settings() {
        // Without fonts there is only the built-in one to choose.
        let Some(font) = installed() else { return };
        let mut s = Session::new();
        s.execute("style", &json!({ "name": "Standard", "widthFactor": 0.8 })).unwrap();
        let mut dim = |y: f64| {
            let r = s.execute("dimlinear", &json!({ "p1": [0, 0], "p2": [10, 0], "at": [5, y] })).unwrap();
            r["handle"].as_str().unwrap().to_string()
        };
        let (one, other) = (dim(3.0), dim(6.0));
        let shown = |s: &mut Session, h: &str| {
            let h = cadcraft_doc::Handle::parse_hex(h).unwrap();
            let rows = crate::properties::describe(s.doc().unwrap(), &[h], None).groups.into_iter().flat_map(|g| g.rows);
            rows.into_iter().find(|r| r.key == KEY).unwrap().value.as_str().unwrap().to_string()
        };
        let plain = shown(&mut s, &other);
        assert_ne!(plain, font);
        s.execute("properties.set", &json!({ "handles": [one], "textFont": font })).unwrap();
        assert_eq!((shown(&mut s, &one), shown(&mut s, &other)), (font.clone(), plain));
        // The style's font reaches the other dimension, through the same text style.
        let styles = s.doc().unwrap().text_styles.len();
        s.execute("dimstyle", &json!({ "name": "Standard", "textFont": font })).unwrap();
        assert_eq!(shown(&mut s, &other), font);
        let d = s.doc().unwrap();
        assert_eq!(d.text_styles.len(), styles);
        let used = d.text_style(&d.dim_style("Standard").unwrap().text_style).unwrap();
        assert!((used.width_factor - 0.8).abs() < 1e-9);
        // A font that isn't there is refused, and changes nothing.
        assert!(s.execute("dimstyle", &json!({ "name": "Standard", "textFont": "No Such Font" })).is_err());
        assert_eq!(s.doc().unwrap().text_styles.len(), styles);
    }
}

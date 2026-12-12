//! Normalize written expressions at the editor's existing clipboard seam.
use slint_math_input::{Error, gui::ClipboardAccess};

pub(super) fn expression_latex(text: &str) -> Option<String> {
    if text.chars().count() <= 1 {
        return None;
    }
    // Preserve explicit LaTeX, including SMI's $pi$ and $a/b$ fragments.
    // The editor also owns malformed LaTeX so a failed paste is atomic.
    // Within a quoted expression, a backslash can escape a literal quote.
    let prefix = text.split('"').next().unwrap_or_default();
    if text.trim_start().starts_with('$')
        || prefix.contains('\\')
        || prefix.contains("^{")
        || prefix.contains("_{")
    {
        return Some(text.to_owned());
    }
    let node = r#try::math_answer::recognize_inline(text, true)?;
    // A bare name is still a command. Let the live editor create its slots.
    if node.kind == r#try::math_editor::Kind::Operator {
        return None;
    }
    // The clipboard reader also needs to distinguish parsed LaTeX from typing.
    Some(format!("${}$", node.tex()))
}

pub(super) fn normalize(access: impl ClipboardAccess) -> impl ClipboardAccess {
    FormulaClipboard(access)
}

struct FormulaClipboard<C>(C);

impl<C: ClipboardAccess> ClipboardAccess for FormulaClipboard<C> {
    fn read_text(&mut self) -> Result<String, Error> {
        let text = self.0.read_text()?;
        Ok(expression_latex(&text).unwrap_or(text))
    }

    fn write_text(&mut self, text: String) -> Result<(), Error> {
        self.0.write_text(text)
    }
}

#[derive(Default)]
pub(super) struct SystemClipboard(Option<arboard::Clipboard>);

impl SystemClipboard {
    fn handle(&mut self) -> Result<&mut arboard::Clipboard, Error> {
        if self.0.is_none() {
            self.0 = Some(arboard::Clipboard::new().map_err(clipboard_error)?);
        }
        Ok(self.0.as_mut().expect("clipboard initialized"))
    }
}

fn clipboard_error(error: arboard::Error) -> Error {
    Error {
        message: format!("Clipboard: {error}"),
        offset: None,
    }
}

impl ClipboardAccess for SystemClipboard {
    fn read_text(&mut self) -> Result<String, Error> {
        self.handle()?.get_text().map_err(clipboard_error)
    }

    fn write_text(&mut self, text: String) -> Result<(), Error> {
        self.handle()?.set_text(text).map_err(clipboard_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint_math_input::{Action, Editor};

    #[test]
    fn pasted_scripts_replace_one_selection_and_undo_in_one_step() {
        for (written, expected) in [
            ("x¹²", "x^{12}"),
            ("x²³", "x^{23}"),
            ("x⁻²", "x^{-2}"),
            ("x⁻¹²", "x^{-12}"),
            ("x⁴⁵", "x^{45}"),
            ("a₁₂²", "a_{12}^{2}"),
            ("x¹²y", "x^{12}y"),
            ("x²³+1", "x^{23}+1"),
            ("x²/y³", r"\frac{x^{2}}{y^{3}}"),
            (r#""H₂O − m²"x⁻²"#, r"\text{H₂O − m²}x^{-2}"),
        ] {
            let mut editor = Editor::new();
            editor.structured_typing = true;
            editor.import_latex("old").unwrap();
            editor.apply(Action::SelectAll).unwrap();
            editor.paste(&expression_latex(written).unwrap()).unwrap();
            assert_eq!(editor.latex().unwrap(), expected, "{written}");
            editor.apply(Action::Undo).unwrap();
            assert_eq!(editor.latex().unwrap(), "old");
            assert!(editor.has_selection());
        }
    }

    #[test]
    fn explicit_clipboard_markup_bypasses_shorthand_recognition() {
        for source in ["$pi$", "$a/b$", r"\text{x²}", "x^{2}", r"x\ "] {
            assert_eq!(expression_latex(source).as_deref(), Some(source));
        }
        for key in ["x", "/", "²", "log"] {
            assert!(expression_latex(key).is_none(), "{key}");
        }
        let mut editor = Editor::new();
        editor.import_latex("a+b").unwrap();
        editor.apply(Action::SelectAll).unwrap();
        let before = editor.draft().unwrap();
        assert!(
            editor
                .paste(&expression_latex(r"\frac{1}{").unwrap())
                .is_err()
        );
        assert_eq!(editor.draft().unwrap(), before);
    }
}

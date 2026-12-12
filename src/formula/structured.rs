use super::{NativeText, RenderedFormula, output};
use crate::math_structure::native_text_layout;
use crate::tr;
use slint::{Rgba8Pixel, SharedPixelBuffer};

pub(super) fn render(
    mut editor: slint_math_input::Editor,
    font_size_pt: u16,
    scale_factor: f32,
    ink: (u8, u8, u8),
) -> Result<RenderedFormula, String> {
    let scale = output::scale(scale_factor);
    editor.font_size = f32::from(font_size_pt) * 96.0 / 72.0;
    let (editor, spans) =
        native_text_layout(editor).ok_or_else(|| tr!("无法建立公式图片。").to_owned())?;
    let layout = editor.layout();
    output::check_size(
        (layout.width * scale).ceil() as u32,
        (layout.height * scale).ceil() as u32,
    )?;
    let mut texts = vec![];
    for span in spans {
        let rect = layout
            .range_rects(span.row, span.index, span.index + 1)
            .into_iter()
            .next()
            .ok_or_else(|| tr!("无法建立公式图片。").to_owned())?;
        let caret = layout
            .caret(slint_math_input::Position {
                row: span.row,
                offset: span.index,
            })
            .ok_or_else(|| tr!("无法建立公式图片。").to_owned())?;
        let font_size = caret.rect.height;
        texts.push(NativeText {
            text: span.text,
            x: rect.x,
            y: caret.rect.y - font_size * 0.1,
            width: rect.width,
            height: font_size * 1.2,
            font_size,
        });
    }
    let rendered = editor.render(scale).map_err(|error| error.to_string())?;
    let mut pixels =
        SharedPixelBuffer::<Rgba8Pixel>::new(rendered.pixel_width, rendered.pixel_height);
    for (target, source) in pixels
        .make_mut_bytes()
        .chunks_exact_mut(4)
        .zip(rendered.pixels.chunks_exact(4))
    {
        let alpha = source[3];
        target.copy_from_slice(&[
            (u16::from(ink.0) * u16::from(alpha) / 255) as u8,
            (u16::from(ink.1) * u16::from(alpha) / 255) as u8,
            (u16::from(ink.2) * u16::from(alpha) / 255) as u8,
            alpha,
        ]);
    }
    output::finish(
        pixels,
        scale,
        (layout.width, layout.height),
        texts,
        vec![],
        true,
    )
}

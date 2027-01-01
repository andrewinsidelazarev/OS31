//! Слова, которые что-то значат в CSS: `block`, `center`, `none`. В значениях хранится номер слова.

/// Порядок мест в алфавите: слово ищется делением пополам. Считается при сборке программы.
pub const fn sorted<const N: usize>(texts: &[&str; N]) -> [u16; N] {
    let mut order = [0u16; N];
    let mut count = 0;
    while count < N {
        let mut at = count;
        while at > 0 && less(texts[count], texts[order[at - 1] as usize]) {
            order[at] = order[at - 1];
            at -= 1;
        }
        order[at] = count as u16;
        count += 1;
    }
    order
}
const fn less(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut at = 0;
    while at < a.len() && at < b.len() {
        if a[at] != b[at] {
            return a[at] < b[at];
        }
        at += 1;
    }
    a.len() < b.len()
}
/// Место текста в списке; большие латинские буквы равны маленьким.
pub fn find(texts: &[&str], order: &[u16], text: &str) -> Option<u16> {
    let bytes = text.as_bytes();
    let found = order.binary_search_by(|index| texts[*index as usize].bytes().cmp(bytes.iter().map(u8::to_ascii_lowercase)));
    found.ok().map(|at| order[at])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Word(pub u16);
macro_rules! words {
    ($($id:ident $($text:literal)?,)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Order { $($id,)* }
        #[allow(non_upper_case_globals)]
        pub mod w {
            use super::{Word, Order};
            $(pub const $id: Word = Word(Order::$id as u16);)*
        }
        const COUNT: usize = [$(Order::$id as u16,)*].len();
        const TEXTS: [&str; COUNT] = [$(words!(@ $id $($text)?),)*];
    };
    (@ $id:ident $text:literal) => { $text };
    (@ $id:ident) => { stringify!($id) };
}
static SORTED: [u16; COUNT] = sorted(&TEXTS);
impl Word {
    pub fn find(text: &str) -> Option<Word> {
        find(&TEXTS, &SORTED, text).map(Word)
    }
    pub fn text(self) -> &'static str {
        TEXTS[self.0 as usize]
    }
}
words! {
    inherit, initial, unset, revert, revert_layer "revert-layer",
    auto, none, normal, all, both, current "currentcolor", transparent,
    // Вид коробки.
    block, inline, inline_block "inline-block", flex, inline_flex "inline-flex", grid, inline_grid "inline-grid", contents, flow_root "flow-root", list_item "list-item",
    table, inline_table "inline-table", table_row "table-row", table_cell "table-cell", table_row_group "table-row-group", table_header_group "table-header-group",
    table_footer_group "table-footer-group", table_column "table-column", table_column_group "table-column-group", table_caption "table-caption", ruby, ruby_text "ruby-text",
    webkit_box "-webkit-box", webkit_inline_box "-webkit-inline-box",
    webkit_center "-webkit-center", webkit_right "-webkit-right", webkit_left "-webkit-left",
    r#static "static", relative, absolute, fixed, sticky, webkit_sticky "-webkit-sticky",
    left, right, top, bottom, center, start, end, inline_start "inline-start", inline_end "inline-end", middle, baseline, sub, super_ "super", text_top "text-top", text_bottom "text-bottom",
    content_box "content-box", border_box "border-box", padding_box "padding-box", fill_box "fill-box", stroke_box "stroke-box", view_box "view-box", margin_box "margin-box", no_clip "no-clip", match_source "match-source", alpha, luminance, add, subtract, intersect, exclude, source_over "source-over", source_in "source-in", source_out "source-out", xor,
    visible, hidden, clip, scroll, overlay, collapse, separate, fixed_table "fixed-table",
    min_content "min-content", max_content "max-content", fit_content "fit-content", webkit_fill_available "-webkit-fill-available", stretch, moz_available "-moz-available",
    row, column, row_reverse "row-reverse", column_reverse "column-reverse", nowrap, wrap, wrap_reverse "wrap-reverse", dense,
    flex_start "flex-start", flex_end "flex-end", self_start "self-start", self_end "self-end", space_between "space-between", space_around "space-around", space_evenly "space-evenly",
    safe, unsafe_ "unsafe", first, last, legacy,
    span, auto_fill "auto-fill", auto_fit "auto-fit", subgrid, masonry,
    // Линии и фон.
    solid, dashed, dotted, double, groove, ridge, inset, outset, wavy, thin, medium, thick,
    repeat, repeat_x "repeat-x", repeat_y "repeat-y", no_repeat "no-repeat", space, round, cover, contain, local, text,
    fill, scale_down "scale-down", closest_side "closest-side", farthest_side "farthest-side", closest_corner "closest-corner", farthest_corner "farthest-corner", circle, ellipse, at, to, from, r#in "in",
    // Текст.
    bold, bolder, lighter, italic, oblique, small_caps "small-caps", justify, uppercase, lowercase, capitalize, full_width "full-width", underline, overline, line_through "line-through", blink, ellipsis,
    pre, pre_wrap "pre-wrap", pre_line "pre-line", break_spaces "break-spaces", break_all "break-all", keep_all "keep-all", break_word "break-word", anywhere, manual, preserve, balance, pretty, stable,
    serif, sans_serif "sans-serif", monospace, cursive, fantasy, system_ui "system-ui", ui_monospace "ui-monospace", ui_sans_serif "ui-sans-serif", ui_serif "ui-serif",
    xx_small "xx-small", x_small "x-small", small, large, x_large "x-large", xx_large "xx-large", xxx_large "xxx-large", smaller, larger,
    condensed, semi_condensed "semi-condensed", extra_condensed "extra-condensed", ultra_condensed "ultra-condensed", expanded, semi_expanded "semi-expanded", extra_expanded "extra-expanded", ultra_expanded "ultra-expanded",
    disc, square, decimal, decimal_leading_zero "decimal-leading-zero", lower_alpha "lower-alpha", upper_alpha "upper-alpha", lower_latin "lower-latin", upper_latin "upper-latin", lower_roman "lower-roman", upper_roman "upper-roman", lower_greek "lower-greek",
    disclosure_open "disclosure-open", disclosure_closed "disclosure-closed", inside, outside, ltr, rtl, embed, isolate, isolate_override "isolate-override", bidi_override "bidi-override", plaintext,
    horizontal_tb "horizontal-tb", vertical_rl "vertical-rl", vertical_lr "vertical-lr", mixed, upright,
    open_quote "open-quote", close_quote "close-quote", no_open_quote "no-open-quote", no_close_quote "no-close-quote",
    // Мышь и прочее.
    pointer, default, crosshair, move_ "move", wait, help, progress, grab, grabbing, not_allowed "not-allowed", no_drop "no-drop", zoom_in "zoom-in", zoom_out "zoom-out", cell, copy, alias, context_menu "context-menu",
    col_resize "col-resize", row_resize "row-resize", n_resize "n-resize", e_resize "e-resize", s_resize "s-resize", w_resize "w-resize", ne_resize "ne-resize", nw_resize "nw-resize", se_resize "se-resize", sw_resize "sw-resize",
    ew_resize "ew-resize", ns_resize "ns-resize", nesw_resize "nesw-resize", nwse_resize "nwse-resize", all_scroll "all-scroll", vertical_text "vertical-text",
    painted, visible_painted "visiblepainted", visible_fill "visiblefill", visible_stroke "visiblestroke", stroke, bounding_box "bounding-box", evenodd, nonzero, butt, miter, bevel, pixelated, crisp_edges "crisp-edges", optimize_speed "optimizespeed", optimize_quality "optimizequality",
    horizontal, vertical, button, textfield, menulist, checkbox, radio, searchfield, listbox, textarea, slider_horizontal "slider-horizontal", push_button "push-button", square_button "square-button",
    strict, content, layout, paint, size, style, alternate, reverse, alternate_reverse "alternate-reverse", forwards, backwards, infinite, running, paused,
    linear, ease, ease_in "ease-in", ease_out "ease-out", ease_in_out "ease-in-out", step_start "step-start", step_end "step-end", jump_start "jump-start", jump_end "jump-end", jump_none "jump-none", jump_both "jump-both",
    multiply, screen, darken, lighten, color_dodge "color-dodge", color_burn "color-burn", hard_light "hard-light", soft_light "soft-light", difference, exclusion, hue, saturation, color, luminosity, plus_lighter "plus-lighter",
    smooth, light, dark, only, slice, clone, avoid, always, page, balance_all "balance-all", pan_x "pan-x", pan_y "pan-y", pinch_zoom "pinch-zoom", manipulation, x, y, mandatory, proximity, numeric,
    before_edge "before-edge", text_before_edge "text-before-edge", central, hanging, mathematical, alphabetic, ideographic, tabular_nums "tabular-nums", antialiased, grayscale_font "grayscale-font", from_image "from-image",
    fixed_layout "fixed-layout", weight, contextual, optional, swap, fallback, geometric_precision "geometricprecision", optimize_legibility "optimizelegibility", self_ "self", srgb, srgb_linear "srgb-linear", oklab, oklch, lab, lch, hsl, hwb, xyz, xyz_d65 "xyz-d65", xyz_d50 "xyz-d50", display_p3 "display-p3",
    shorter, longer, increasing, decreasing, allow_discrete "allow-discrete", most_inline_size "most-inline-size", inline_size "inline-size",
    // Функции.
    calc, webkit_calc "-webkit-calc", min, max, clamp, plus "+", minus "-", times "*", divide "/", abs, sign, r#mod "mod", rem, pow, sqrt, hypot, sin, cos, tan, exp, log, atan2, round_down "down", round_up "up", nearest, to_zero "to-zero",
    line_names "[]", minmax, rgb, rgba, hsla, color_mix "color-mix", light_dark "light-dark", env, attr, counter, counters, url, image_set "image-set", webkit_image_set "-webkit-image-set", element, cross_fade "cross-fade",
    linear_gradient "linear-gradient", radial_gradient "radial-gradient", conic_gradient "conic-gradient", repeating_linear_gradient "repeating-linear-gradient", repeating_radial_gradient "repeating-radial-gradient", repeating_conic_gradient "repeating-conic-gradient",
    webkit_linear_gradient "-webkit-linear-gradient", webkit_gradient "-webkit-gradient", webkit_radial_gradient "-webkit-radial-gradient",
    translate, translate_x "translatex", translate_y "translatey", translate_z "translatez", translate_3d "translate3d", scale, scale_x "scalex", scale_y "scaley", scale_z "scalez", scale_3d "scale3d",
    rotate, rotate_x "rotatex", rotate_y "rotatey", rotate_z "rotatez", rotate_3d "rotate3d", skew, skew_x "skewx", skew_y "skewy", matrix, matrix_3d "matrix3d", perspective,
    blur, brightness, contrast, drop_shadow "drop-shadow", grayscale, hue_rotate "hue-rotate", invert, opacity, saturate, sepia,
    polygon, path, rect, xywh, shape, cubic_bezier "cubic-bezier", steps, frames, spring,
}

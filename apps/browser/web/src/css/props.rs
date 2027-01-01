//! Свойства CSS: какие бывают, что в них можно написать, наследуются ли и чему равны, если их не назвали.
//!
//! Сокращённые свойства (`margin`, `background`, `font`) сразу раскладываются на полные: `margin-top`, `margin-right`…
use super::{
    color,
    value::*,
    word::{Word, find, sorted, w},
};
use alloc::{rc::Rc, vec::Vec};

/// Номер свойства. Полные идут первыми, за ними сокращённые.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Prop(pub u16);

pub enum Check {
    /// Одно из этих слов.
    Words(&'static [Word]),
    /// Длина или проценты; отрицательные нельзя.
    Size(&'static [Word]),
    /// Длина или проценты любого знака.
    Length(&'static [Word]),
    Color(&'static [Word]),
    Number(&'static [Word]),
    /// Несколько значений одного рода через запятую.
    Many(fn(&[Val]) -> Option<Val>),
    Own(fn(&[Val]) -> Option<Val>),
    Any,
}
pub struct About {
    pub name: &'static str,
    pub check: Check,
    pub initial: &'static str,
}
macro_rules! props {
    (inherited { $($a:ident $a_name:literal $a_first:literal $a_check:expr;)* } own { $($b:ident $b_name:literal $b_first:literal $b_check:expr;)* } short { $($c:ident $c_name:literal,)* }) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u16)]
        enum Order { $($a,)* INHERITED_END, $($b,)* }
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Shorts { $($c,)* }
        #[allow(non_upper_case_globals)]
        pub mod p {
            use super::{Prop, Order, Shorts, OWN_START, INHERITED, LONGS};
            $(pub const $a: Prop = Prop(Order::$a as u16);)*
            $(pub const $b: Prop = Prop(Order::$b as u16 - INHERITED as u16 - 1 + OWN_START as u16);)*
            $(pub const $c: Prop = Prop(LONGS as u16 + Shorts::$c as u16);)*
        }
        pub const INHERITED: usize = Order::INHERITED_END as usize;
        const OWN: usize = [$($b_name,)*].len();
        const SHORTS: usize = [$($c_name,)*].len();
        static INHERITED_ABOUT: [About; INHERITED] = [$(About { name: $a_name, check: $a_check, initial: $a_first },)*];
        static OWN_ABOUT: [About; OWN] = [$(About { name: $b_name, check: $b_check, initial: $b_first },)*];
        const NAMES: [&str; INHERITED + OWN + SHORTS] = [$($a_name,)* $($b_name,)* $($c_name,)*];
    };
}
/// Свойства лежат в стиле пачками по столько штук; наследуемые занимают целое число пачек.
pub const PACK: usize = 16;
pub const OWN_START: usize = INHERITED.div_ceil(PACK) * PACK;
pub const LONGS: usize = (OWN_START + OWN).div_ceil(PACK) * PACK;
pub const PACKS: usize = LONGS / PACK;
static SORTED: [u16; INHERITED + OWN + SHORTS] = sorted(&NAMES);

pub fn about(prop: Prop) -> Option<&'static About> {
    let at = prop.0 as usize;
    if at < OWN_START { INHERITED_ABOUT.get(at) } else { OWN_ABOUT.get(at - OWN_START) }
}
impl Prop {
    pub fn find(name: &str) -> Option<Prop> {
        let name = match name.strip_prefix("-webkit-").or_else(|| name.strip_prefix("-moz-")) {
            Some("box-orient" | "box-pack" | "box-align" | "box-flex" | "box-direction") => return None,
            Some("line-clamp") => "line-clamp",
            Some("text-fill-color") => "-webkit-text-fill-color",
            Some(rest) => rest,
            None => name,
        };
        let name = match name {
            "word-wrap" => "overflow-wrap",
            "grid-gap" => "gap",
            "grid-row-gap" => "row-gap",
            "grid-column-gap" => "column-gap",
            "margin-inline-start" => "margin-left",
            "margin-inline-end" => "margin-right",
            "margin-block-start" => "margin-top",
            "margin-block-end" => "margin-bottom",
            "padding-inline-start" => "padding-left",
            "padding-inline-end" => "padding-right",
            "padding-block-start" => "padding-top",
            "padding-block-end" => "padding-bottom",
            "inset-inline-start" => "left",
            "inset-inline-end" => "right",
            "inset-block-start" => "top",
            "inset-block-end" => "bottom",
            "inline-size" => "width",
            "block-size" => "height",
            "min-inline-size" => "min-width",
            "min-block-size" => "min-height",
            "max-inline-size" => "max-width",
            "max-block-size" => "max-height",
            "border-inline-start" => "border-left",
            "border-inline-end" => "border-right",
            "border-block-start" => "border-top",
            "border-block-end" => "border-bottom",
            "border-inline-start-width" => "border-left-width",
            "border-inline-end-width" => "border-right-width",
            "border-block-start-width" => "border-top-width",
            "border-block-end-width" => "border-bottom-width",
            "border-inline-start-color" => "border-left-color",
            "border-inline-end-color" => "border-right-color",
            "border-block-start-color" => "border-top-color",
            "border-block-end-color" => "border-bottom-color",
            "border-inline-start-style" => "border-left-style",
            "border-inline-end-style" => "border-right-style",
            "border-block-start-style" => "border-top-style",
            "border-block-end-style" => "border-bottom-style",
            "border-start-start-radius" => "border-top-left-radius",
            "border-start-end-radius" => "border-top-right-radius",
            "border-end-start-radius" => "border-bottom-left-radius",
            "border-end-end-radius" => "border-bottom-right-radius",
            "overflow-inline" => "overflow-x",
            "overflow-block" => "overflow-y",
            other => other,
        };
        let at = find(&NAMES, &SORTED, name)? as usize;
        Some(Prop(if at < INHERITED { at } else if at < INHERITED + OWN { at - INHERITED + OWN_START } else { at - INHERITED - OWN + LONGS } as u16))
    }
    pub fn is_short(self) -> bool {
        self.0 as usize >= LONGS
    }
    pub fn is_inherited(self) -> bool {
        (self.0 as usize) < OWN_START
    }
    pub fn name(self) -> &'static str {
        if self.is_short() { NAMES[self.0 as usize - LONGS + INHERITED + OWN] } else { about(self).map_or("", |about| about.name) }
    }
    pub fn longs() -> impl Iterator<Item = Prop> {
        (0..LONGS as u16).map(Prop).filter(|prop| about(*prop).is_some())
    }
}
/// Свойства, которые здесь ничего не меняют, но существуют: программы проверяют, знает ли их браузер.
pub fn is_harmless(name: &str) -> bool {
    const LIST: &[&str] = &[
        "accent-color", "all", "anchor-name", "backface-visibility", "break-after", "break-before", "break-inside", "caret-color", "column-fill", "column-rule", "column-span",
        "contain-intrinsic-size", "container", "container-name", "container-type", "content-visibility", "counter-set", "field-sizing", "font-display", "font-feature-settings", "font-kerning",
        "font-optical-sizing", "font-size-adjust", "font-synthesis", "font-variant-ligatures", "font-variant-numeric", "font-variation-settings", "forced-color-adjust",
        "hanging-punctuation", "hyphens", "image-orientation", "interpolate-size", "line-break", "math-style", "offset-path", "orphans", "overflow-anchor", "overscroll-behavior", "overscroll-behavior-x",
        "overscroll-behavior-y", "page-break-after", "page-break-before", "page-break-inside", "paint-order", "perspective", "perspective-origin", "position-anchor", "print-color-adjust", "scroll-behavior", "scroll-margin",
        "scroll-margin-top", "scroll-padding", "scroll-padding-top", "scroll-snap-align", "scroll-snap-stop", "scroll-snap-type", "scroll-timeline", "scrollbar-color", "scrollbar-gutter",
        "shape-outside", "shape-rendering", "tap-highlight-color", "text-combine-upright", "text-emphasis", "text-orientation", "text-size-adjust", "text-wrap", "text-wrap-mode", "text-wrap-style",
        "touch-action", "touch-callout", "transform-box", "transform-style", "transition-behavior", "user-drag", "view-transition-name", "widows", "will-change", "zoom", "overflow-scrolling", "font-smoothing", "osx-font-smoothing",
        "box-orient", "box-pack", "box-align", "box-flex", "columns", "column-count", "column-width", "vector-effect", "white-space-collapse", "animation-timeline", "animation-range", "border-image", "mask-border",
    ];
    let name = name.strip_prefix("-webkit-").or_else(|| name.strip_prefix("-moz-")).unwrap_or(name);
    LIST.contains(&name)
}

const LINE: &[Word] = &[w::none, w::hidden, w::dotted, w::dashed, w::solid, w::double, w::groove, w::ridge, w::inset, w::outset];
const WIDTH_WORDS: &[Word] = &[w::thin, w::medium, w::thick];
const BOX_WORDS: &[Word] = &[w::auto, w::min_content, w::max_content, w::fit_content, w::webkit_fill_available, w::moz_available, w::stretch];
const MAX_WORDS: &[Word] = &[w::none, w::min_content, w::max_content, w::fit_content, w::webkit_fill_available, w::stretch];
const ALIGN_ITEMS: &[Word] = &[w::normal, w::stretch, w::center, w::start, w::end, w::flex_start, w::flex_end, w::self_start, w::self_end, w::baseline, w::left, w::right, w::legacy];
const ALIGN_SELF: &[Word] = &[w::auto, w::normal, w::stretch, w::center, w::start, w::end, w::flex_start, w::flex_end, w::self_start, w::self_end, w::baseline, w::left, w::right];
const ALIGN_CONTENT: &[Word] = &[
    w::normal, w::stretch, w::center, w::start, w::end, w::flex_start, w::flex_end, w::left, w::right, w::space_between, w::space_around, w::space_evenly, w::baseline,
];
const OVERFLOW: &[Word] = &[w::visible, w::hidden, w::clip, w::scroll, w::auto, w::overlay];
const BOXES: &[Word] = &[w::border_box, w::padding_box, w::content_box, w::text];

props! {
    inherited {
        color "color" "#000" Check::Color(&[]);
        font_size "font-size" "16px" Check::Size(&[w::xx_small, w::x_small, w::small, w::medium, w::large, w::x_large, w::xx_large, w::xxx_large, w::smaller, w::larger]);
        font_family "font-family" "serif" Check::Own(families);
        firm_size "-os31-firm-size" "0" Check::Any;
        font_weight "font-weight" "400" Check::Own(font_weight);
        font_style "font-style" "normal" Check::Own(font_style);
        font_stretch "font-stretch" "100%" Check::Any;
        font_variant "font-variant" "normal" Check::Any;
        line_height "line-height" "normal" Check::Own(line_height);
        letter_spacing "letter-spacing" "normal" Check::Length(&[w::normal]);
        word_spacing "word-spacing" "normal" Check::Length(&[w::normal]);
        text_align "text-align" "start" Check::Words(&[w::start, w::end, w::left, w::right, w::center, w::justify, w::webkit_center, w::webkit_right, w::webkit_left, w::inherit]);
        text_indent "text-indent" "0" Check::Length(&[]);
        text_transform "text-transform" "none" Check::Words(&[w::none, w::uppercase, w::lowercase, w::capitalize, w::full_width]);
        white_space "white-space" "normal" Check::Words(&[w::normal, w::nowrap, w::pre, w::pre_wrap, w::pre_line, w::break_spaces]);
        word_break "word-break" "normal" Check::Words(&[w::normal, w::break_all, w::keep_all, w::break_word]);
        overflow_wrap "overflow-wrap" "normal" Check::Words(&[w::normal, w::break_word, w::anywhere]);
        tab_size "tab-size" "8" Check::Number(&[]);
        visibility "visibility" "visible" Check::Words(&[w::visible, w::hidden, w::collapse]);
        cursor "cursor" "auto" Check::Own(cursor);
        pointer_events "pointer-events" "auto" Check::Words(&[w::auto, w::none, w::all, w::fill, w::stroke, w::painted, w::visible, w::visible_painted, w::visible_fill, w::visible_stroke, w::bounding_box]);
        user_select "user-select" "auto" Check::Words(&[w::auto, w::none, w::text, w::all, w::contain]);
        list_style_type "list-style-type" "disc" Check::Any;
        list_style_position "list-style-position" "outside" Check::Words(&[w::inside, w::outside]);
        list_style_image "list-style-image" "none" Check::Own(image);
        direction "direction" "ltr" Check::Words(&[w::ltr, w::rtl]);
        border_collapse "border-collapse" "separate" Check::Words(&[w::separate, w::collapse]);
        border_spacing "border-spacing" "0" Check::Own(lengths);
        caption_side "caption-side" "top" Check::Words(&[w::top, w::bottom]);
        empty_cells "empty-cells" "show" Check::Any;
        text_shadow "text-shadow" "none" Check::Many(shadow);
        quotes "quotes" "auto" Check::Any;
        color_scheme "color-scheme" "normal" Check::Any;
        image_rendering "image-rendering" "auto" Check::Any;
        writing_mode "writing-mode" "horizontal-tb" Check::Any;
        text_fill "-webkit-text-fill-color" "currentcolor" Check::Color(&[]);
        text_rendering "text-rendering" "auto" Check::Any;
        fill "fill" "#000" Check::Own(paint);
        fill_opacity "fill-opacity" "1" Check::Own(fraction);
        fill_rule "fill-rule" "nonzero" Check::Words(&[w::nonzero, w::evenodd]);
        clip_rule "clip-rule" "nonzero" Check::Words(&[w::nonzero, w::evenodd]);
        stroke "stroke" "none" Check::Own(paint);
        stroke_opacity "stroke-opacity" "1" Check::Own(fraction);
        stroke_width "stroke-width" "1px" Check::Size(&[]);
        stroke_linecap "stroke-linecap" "butt" Check::Words(&[w::butt, w::round, w::square]);
        stroke_linejoin "stroke-linejoin" "miter" Check::Words(&[w::miter, w::round, w::bevel]);
        stroke_miterlimit "stroke-miterlimit" "4" Check::Number(&[]);
        stroke_dasharray "stroke-dasharray" "none" Check::Any;
        stroke_dashoffset "stroke-dashoffset" "0" Check::Length(&[]);
        text_anchor "text-anchor" "start" Check::Words(&[w::start, w::middle, w::end]);
    }
    own {
        display "display" "inline" Check::Own(display);
        position "position" "static" Check::Words(&[w::r#static, w::relative, w::absolute, w::fixed, w::sticky, w::webkit_sticky]);
        float "float" "none" Check::Words(&[w::none, w::left, w::right, w::inline_start, w::inline_end]);
        clear "clear" "none" Check::Words(&[w::none, w::left, w::right, w::both, w::inline_start, w::inline_end]);
        box_sizing "box-sizing" "content-box" Check::Words(&[w::content_box, w::border_box]);
        overflow_x "overflow-x" "visible" Check::Words(OVERFLOW);
        overflow_y "overflow-y" "visible" Check::Words(OVERFLOW);
        z_index "z-index" "auto" Check::Number(&[w::auto]);
        opacity "opacity" "1" Check::Own(fraction);
        width "width" "auto" Check::Own(box_size);
        height "height" "auto" Check::Own(box_size);
        min_width "min-width" "auto" Check::Own(box_size);
        min_height "min-height" "auto" Check::Own(box_size);
        max_width "max-width" "none" Check::Own(max_size);
        max_height "max-height" "none" Check::Own(max_size);
        aspect_ratio "aspect-ratio" "auto" Check::Own(ratio);

        top "top" "auto" Check::Length(&[w::auto]);
        right "right" "auto" Check::Length(&[w::auto]);
        bottom "bottom" "auto" Check::Length(&[w::auto]);
        left "left" "auto" Check::Length(&[w::auto]);
        margin_top "margin-top" "0" Check::Length(&[w::auto]);
        margin_right "margin-right" "0" Check::Length(&[w::auto]);
        margin_bottom "margin-bottom" "0" Check::Length(&[w::auto]);
        margin_left "margin-left" "0" Check::Length(&[w::auto]);
        padding_top "padding-top" "0" Check::Size(&[]);
        padding_right "padding-right" "0" Check::Size(&[]);
        padding_bottom "padding-bottom" "0" Check::Size(&[]);
        padding_left "padding-left" "0" Check::Size(&[]);
        vertical_align "vertical-align" "baseline" Check::Length(&[w::baseline, w::sub, w::super_, w::text_top, w::text_bottom, w::middle, w::top, w::bottom]);
        text_overflow "text-overflow" "clip" Check::Any;
        content "content" "normal" Check::Own(content);
        table_layout "table-layout" "auto" Check::Words(&[w::auto, w::fixed]);

        border_top_width "border-top-width" "medium" Check::Size(WIDTH_WORDS);
        border_right_width "border-right-width" "medium" Check::Size(WIDTH_WORDS);
        border_bottom_width "border-bottom-width" "medium" Check::Size(WIDTH_WORDS);
        border_left_width "border-left-width" "medium" Check::Size(WIDTH_WORDS);
        border_top_style "border-top-style" "none" Check::Words(LINE);
        border_right_style "border-right-style" "none" Check::Words(LINE);
        border_bottom_style "border-bottom-style" "none" Check::Words(LINE);
        border_left_style "border-left-style" "none" Check::Words(LINE);
        border_top_color "border-top-color" "currentcolor" Check::Color(&[]);
        border_right_color "border-right-color" "currentcolor" Check::Color(&[]);
        border_bottom_color "border-bottom-color" "currentcolor" Check::Color(&[]);
        border_left_color "border-left-color" "currentcolor" Check::Color(&[]);
        border_top_left_radius "border-top-left-radius" "0" Check::Own(lengths);
        border_top_right_radius "border-top-right-radius" "0" Check::Own(lengths);
        border_bottom_right_radius "border-bottom-right-radius" "0" Check::Own(lengths);
        border_bottom_left_radius "border-bottom-left-radius" "0" Check::Own(lengths);

        background_color "background-color" "transparent" Check::Color(&[]);
        background_image "background-image" "none" Check::Many(image);
        background_position "background-position" "0% 0%" Check::Many(position);
        background_size "background-size" "auto" Check::Many(background_size);
        background_repeat "background-repeat" "repeat" Check::Many(repeat);
        background_origin "background-origin" "padding-box" Check::Many(which_box);
        background_clip "background-clip" "border-box" Check::Many(which_box);
        background_attachment "background-attachment" "scroll" Check::Any;
        box_shadow "box-shadow" "none" Check::Many(shadow);
        outline_width "outline-width" "medium" Check::Size(WIDTH_WORDS);
        outline_style "outline-style" "none" Check::Words(&[w::auto, w::none, w::dotted, w::dashed, w::solid, w::double, w::groove, w::ridge, w::inset, w::outset]);
        outline_color "outline-color" "currentcolor" Check::Color(&[w::auto, w::invert]);
        outline_offset "outline-offset" "0" Check::Length(&[]);
        object_fit "object-fit" "fill" Check::Words(&[w::fill, w::contain, w::cover, w::none, w::scale_down]);
        object_position "object-position" "50% 50%" Check::Own(position);
        appearance "appearance" "none" Check::Any;

        flex_direction "flex-direction" "row" Check::Words(&[w::row, w::row_reverse, w::column, w::column_reverse]);
        flex_wrap "flex-wrap" "nowrap" Check::Words(&[w::nowrap, w::wrap, w::wrap_reverse]);
        flex_grow "flex-grow" "0" Check::Number(&[]);
        flex_shrink "flex-shrink" "1" Check::Number(&[]);
        flex_basis "flex-basis" "auto" Check::Size(&[w::auto, w::content, w::min_content, w::max_content, w::fit_content]);
        order "order" "0" Check::Number(&[]);
        align_items "align-items" "normal" Check::Own(align_items);
        align_self "align-self" "auto" Check::Own(align_self);
        align_content "align-content" "normal" Check::Own(align_content);
        justify_content "justify-content" "normal" Check::Own(align_content);
        justify_items "justify-items" "normal" Check::Own(align_items);
        justify_self "justify-self" "auto" Check::Own(align_self);
        row_gap "row-gap" "normal" Check::Size(&[w::normal]);
        column_gap "column-gap" "normal" Check::Size(&[w::normal]);
        line_clamp "line-clamp" "none" Check::Number(&[w::none]);
        was_inline "-os31-was-inline" "none" Check::Any;
        clip "clip" "auto" Check::Any;

        grid_template_columns "grid-template-columns" "none" Check::Any;
        grid_template_rows "grid-template-rows" "none" Check::Any;
        grid_template_areas "grid-template-areas" "none" Check::Any;
        grid_auto_flow "grid-auto-flow" "row" Check::Any;
        grid_auto_columns "grid-auto-columns" "auto" Check::Any;
        grid_auto_rows "grid-auto-rows" "auto" Check::Any;
        grid_row_start "grid-row-start" "auto" Check::Any;
        grid_row_end "grid-row-end" "auto" Check::Any;
        grid_column_start "grid-column-start" "auto" Check::Any;
        grid_column_end "grid-column-end" "auto" Check::Any;
        text_decoration_line "text-decoration-line" "none" Check::Own(decoration);
        text_decoration_color "text-decoration-color" "currentcolor" Check::Color(&[]);
        text_decoration_style "text-decoration-style" "solid" Check::Words(&[w::solid, w::double, w::dotted, w::dashed, w::wavy]);
        text_decoration_thickness "text-decoration-thickness" "auto" Check::Length(&[w::auto, w::from]);
        text_underline_offset "text-underline-offset" "auto" Check::Length(&[w::auto]);
        unicode_bidi "unicode-bidi" "normal" Check::Any;

        transform "transform" "none" Check::Own(functions);
        transform_origin "transform-origin" "50% 50%" Check::Own(origin);
        translate "translate" "none" Check::Any;
        rotate "rotate" "none" Check::Any;
        scale "scale" "none" Check::Any;
        filter "filter" "none" Check::Own(functions);
        backdrop_filter "backdrop-filter" "none" Check::Own(functions);
        mix_blend_mode "mix-blend-mode" "normal" Check::Any;
        isolation "isolation" "auto" Check::Any;
        clip_path "clip-path" "none" Check::Any;
        mask_image "mask-image" "none" Check::Many(image);
        mask_size "mask-size" "auto" Check::Many(background_size);
        mask_position "mask-position" "0% 0%" Check::Many(position);
        mask_repeat "mask-repeat" "repeat" Check::Many(repeat);
        stop_color "stop-color" "#000" Check::Color(&[]);
        stop_opacity "stop-opacity" "1" Check::Own(fraction);

        animation_name "animation-name" "none" Check::Any;
        animation_duration "animation-duration" "0s" Check::Any;
        animation_delay "animation-delay" "0s" Check::Any;
        animation_iteration "animation-iteration-count" "1" Check::Any;
        animation_direction "animation-direction" "normal" Check::Any;
        animation_fill "animation-fill-mode" "none" Check::Any;
        animation_timing "animation-timing-function" "ease" Check::Any;
        animation_state "animation-play-state" "running" Check::Any;
        transition_property "transition-property" "all" Check::Any;
        transition_duration "transition-duration" "0s" Check::Any;
        transition_delay "transition-delay" "0s" Check::Any;
        transition_timing "transition-timing-function" "ease" Check::Any;
        counter_reset "counter-reset" "none" Check::Any;
        counter_increment "counter-increment" "none" Check::Any;
        resize "resize" "none" Check::Any;
        scroll_margin_top "scroll-margin-top" "0" Check::Length(&[]);
        contain "contain" "none" Check::Any;
        mask_mode "mask-mode" "match-source" Check::Many(mask_mode);
        mask_origin "mask-origin" "border-box" Check::Many(which_box);
        mask_clip "mask-clip" "border-box" Check::Many(mask_clip);
        mask_composite "mask-composite" "add" Check::Many(composite);
        scrollbar_width "scrollbar-width" "auto" Check::Any;
        x "x" "0" Check::Length(&[w::auto]);
        y "y" "0" Check::Length(&[w::auto]);
        r "r" "0" Check::Length(&[]);
        cx "cx" "0" Check::Length(&[]);
        cy "cy" "0" Check::Length(&[]);
        rx "rx" "auto" Check::Length(&[w::auto]);
        ry "ry" "auto" Check::Length(&[w::auto]);
        d "d" "none" Check::Any;
    }
    short {
        margin "margin", padding "padding", inset "inset", margin_inline "margin-inline", margin_block "margin-block", padding_inline "padding-inline", padding_block "padding-block",
        inset_inline "inset-inline", inset_block "inset-block", border "border", border_width "border-width", border_style "border-style", border_color "border-color",
        border_top "border-top", border_right "border-right", border_bottom "border-bottom", border_left "border-left", border_inline "border-inline", border_block "border-block",
        border_radius "border-radius", background "background", font "font", flex "flex", flex_flow "flex-flow", gap "gap", overflow "overflow", outline "outline", list_style "list-style",
        text_decoration "text-decoration", grid_area "grid-area", grid_row "grid-row", grid_column "grid-column", grid_template "grid-template", grid "grid", place_items "place-items",
        place_content "place-content", place_self "place-self", animation "animation", transition "transition", mask "mask", background_position_x "background-position-x", background_position_y "background-position-y",
        all "all",
    }
}

// ───────── Проверки ─────────

fn one(items: &[Val]) -> Option<&Val> {
    if let [one] = items { Some(one) } else { None }
}
fn is_length(val: &Val, negative: bool) -> bool {
    match val {
        Val::Num(number) => *number == 0.0,
        Val::Dim(number, unit) => (negative || *number >= 0.0) && !matches!(unit, Unit::Fr | Unit::Deg | Unit::Second | Unit::Dppx),
        Val::Func(func) => matches!(func.name, w::plus | w::minus | w::times | w::divide | w::min | w::max | w::clamp | w::abs | w::round | w::r#mod | w::rem),
        _ => false,
    }
}
/// Голый ноль — тоже длина.
fn as_length(val: &Val) -> Val {
    if let Val::Num(_) = val { ZERO } else { val.clone() }
}
fn length(items: &[Val], words: &[Word], negative: bool) -> Option<Val> {
    let val = one(items)?;
    match val {
        Val::Word(word) if words.contains(word) => Some(val.clone()),
        _ if is_length(val, negative) => Some(as_length(val)),
        _ => None,
    }
}
fn as_color(val: &Val) -> Option<Val> {
    match val {
        Val::Color(_) => Some(val.clone()),
        Val::Word(w::current) => Some(val.clone()),
        Val::Word(w::transparent) => Some(Val::Color(color::CLEAR)),
        Val::Word(word) => color::system(word.text()).map(Val::Color),
        Val::Name(name) => color::system(name).map(Val::Color),
        Val::Func(func) if matches!(func.name, w::color_mix | w::light_dark) => Some(val.clone()),
        _ => None,
    }
}
pub fn check(prop: Prop, items: &[Val]) -> Option<Val> {
    if let [Val::Word(word @ (w::inherit | w::initial | w::unset | w::revert | w::revert_layer))] = items {
        return Some(Val::Word(*word));
    }
    match &about(prop)?.check {
        Check::Words(words) => one(items).filter(|val| val.word().is_some_and(|word| words.contains(&word))).cloned(),
        Check::Size(words) => length(items, words, false),
        Check::Length(words) => length(items, words, true),
        Check::Color(words) => {
            let val = one(items)?;
            if val.word().is_some_and(|word| words.contains(&word)) { Some(val.clone()) } else { as_color(val) }
        }
        Check::Number(words) => match one(items)? {
            val @ Val::Num(_) => Some(val.clone()),
            val @ Val::Word(word) if words.contains(word) => Some(val.clone()),
            _ => None,
        },
        Check::Many(run) => {
            let layers: Option<Vec<Val>> = items.split(|item| *item == COMMA).map(run).collect();
            let mut layers = layers?;
            if layers.len() == 1 { layers.pop() } else { Some(Val::Commas(layers.into())) }
        }
        Check::Own(run) => run(items),
        Check::Any => whole(items),
    }
}
fn families(items: &[Val]) -> Option<Val> {
    let mut names = Vec::new();
    for group in items.split(|item| *item == COMMA) {
        names.push(match group {
            [Val::Text(name)] => Val::Name(name.clone()),
            [Val::Word(word @ (w::serif | w::sans_serif | w::monospace | w::cursive | w::fantasy | w::system_ui | w::ui_monospace | w::ui_sans_serif | w::ui_serif))] => Val::Word(*word),
            [] => return None,
            words => {
                // Имя из нескольких слов без кавычек: `Lucida Console`.
                let mut name = alloc::string::String::new();
                for word in words {
                    if !matches!(word, Val::Name(_) | Val::Word(_) | Val::Color(_)) {
                        return None;
                    }
                    if !name.is_empty() {
                        name.push(' ');
                    }
                    word.write(&mut name);
                }
                Val::Name(name.into())
            }
        });
    }
    Some(if names.len() == 1 { names.pop()? } else { Val::Commas(names.into()) })
}
fn font_weight(items: &[Val]) -> Option<Val> {
    Some(match one(items)? {
        Val::Num(number) if (1.0..=1000.0).contains(number) => Val::Num(*number),
        Val::Word(w::normal) => Val::Num(400.0),
        Val::Word(w::bold) => Val::Num(700.0),
        val @ Val::Word(w::bolder | w::lighter) => val.clone(),
        _ => return None,
    })
}
fn font_style(items: &[Val]) -> Option<Val> {
    items.first().filter(|val| matches!(val, Val::Word(w::normal | w::italic | w::oblique))).cloned()
}
fn line_height(items: &[Val]) -> Option<Val> {
    match one(items)? {
        val @ Val::Num(number) if *number >= 0.0 => Some(val.clone()),
        _ => length(items, &[w::normal], false),
    }
}
fn cursor(items: &[Val]) -> Option<Val> {
    items.last().filter(|val| val.word().is_some()).cloned()
}
fn paint(items: &[Val]) -> Option<Val> {
    match items.first()? {
        val @ (Val::Url(_) | Val::Word(w::none)) => Some(val.clone()),
        val => as_color(val),
    }
}
fn fraction(items: &[Val]) -> Option<Val> {
    match one(items)? {
        Val::Num(number) => Some(Val::Num(number.clamp(0.0, 1.0))),
        Val::Dim(number, Unit::Percent) => Some(Val::Num((number / 100.0).clamp(0.0, 1.0))),
        _ => None,
    }
}
fn lengths(items: &[Val]) -> Option<Val> {
    if items.is_empty() || items.len() > 2 || !items.iter().all(|item| is_length(item, false)) {
        return None;
    }
    whole(&items.iter().map(as_length).collect::<Vec<_>>())
}
fn box_size(items: &[Val]) -> Option<Val> {
    if let [val @ Val::Func(func)] = items
        && func.name == w::fit_content
    {
        return Some(val.clone());
    }
    length(items, BOX_WORDS, false)
}
fn max_size(items: &[Val]) -> Option<Val> {
    length(items, MAX_WORDS, false)
}
fn ratio(items: &[Val]) -> Option<Val> {
    let items: Vec<Val> = items.iter().filter(|item| !item.is(w::auto)).cloned().collect();
    match &items[..] {
        [] => Some(Val::Word(w::auto)),
        [Val::Num(wide)] if *wide > 0.0 => Some(Val::Num(*wide)),
        [Val::Num(wide), Val::Sign(b'/'), Val::Num(high)] if *wide > 0.0 && *high > 0.0 => Some(Val::Num(wide / high)),
        _ => None,
    }
}
fn display(items: &[Val]) -> Option<Val> {
    let word = match items {
        [Val::Word(word)] => *word,
        // Новая запись из двух слов: `inline flex`.
        [Val::Word(w::inline), Val::Word(inner)] => match *inner {
            w::flex => w::inline_flex,
            w::grid => w::inline_grid,
            w::flow_root => w::inline_block,
            w::table => w::inline_table,
            _ => return None,
        },
        [Val::Word(w::block), Val::Word(inner)] => *inner,
        _ => return None,
    };
    let word = match word {
        w::webkit_box => w::webkit_box,
        w::webkit_inline_box => w::inline_flex,
        word => word,
    };
    matches!(
        word,
        w::none | w::block | w::inline | w::inline_block | w::flex | w::inline_flex | w::grid | w::inline_grid | w::contents | w::flow_root | w::list_item | w::table | w::inline_table | w::table_row
            | w::table_cell | w::table_row_group | w::table_header_group | w::table_footer_group | w::table_column | w::table_column_group | w::table_caption | w::webkit_box | w::ruby | w::ruby_text
    )
    .then_some(Val::Word(word))
}
fn content(items: &[Val]) -> Option<Val> {
    // После косой черты — подпись для чтения вслух.
    let items = items.split(|item| *item == SLASH).next()?;
    let good = items.iter().all(|item| match item {
        Val::Text(_) | Val::Url(_) | Val::Word(w::none | w::normal | w::open_quote | w::close_quote | w::no_open_quote | w::no_close_quote) => true,
        Val::Func(func) => matches!(func.name, w::attr | w::counter | w::counters | w::linear_gradient),
        _ => false,
    });
    if good { whole(items) } else { None }
}
fn image(items: &[Val]) -> Option<Val> {
    let val = one(items)?;
    let good = match val {
        Val::Url(_) | Val::Word(w::none) => true,
        Val::Func(func) => matches!(
            func.name,
            w::linear_gradient | w::radial_gradient | w::conic_gradient | w::repeating_linear_gradient | w::repeating_radial_gradient | w::repeating_conic_gradient | w::webkit_linear_gradient | w::webkit_gradient | w::webkit_radial_gradient
        ),
        _ => false,
    };
    good.then(|| val.clone())
}
/// Место: `center`, `right 10px top 20px`, `50% 0`. Ответ — всегда два числа.
pub fn position(items: &[Val]) -> Option<Val> {
    let percent = |number: f32| Val::Dim(number, Unit::Percent);
    let (mut across, mut down): (Option<Val>, Option<Val>) = (None, None);
    let mut at = 0;
    while at < items.len() {
        let next = items.get(at + 1).filter(|next| is_length(next, true) && items.len() > 2);
        let from_end = |next: &Val| fold(w::minus, alloc::vec![percent(100.0), as_length(next)]);
        match &items[at] {
            Val::Word(word @ (w::left | w::right)) => {
                across = Some(match next {
                    Some(next) if *word == w::left => as_length(next),
                    Some(next) => from_end(next),
                    None => percent(if *word == w::left { 0.0 } else { 100.0 }),
                });
                at += next.is_some() as usize;
            }
            Val::Word(word @ (w::top | w::bottom)) => {
                down = Some(match next {
                    Some(next) if *word == w::top => as_length(next),
                    Some(next) => from_end(next),
                    None => percent(if *word == w::top { 0.0 } else { 100.0 }),
                });
                at += next.is_some() as usize;
            }
            Val::Word(w::center) => {
                let vertical_next = matches!(items.get(at + 1), Some(Val::Word(w::left | w::right)));
                if across.is_none() && !vertical_next { across = Some(percent(50.0)) } else { down = Some(percent(50.0)) }
            }
            val if is_length(val, true) => {
                if across.is_none() { across = Some(as_length(val)) } else { down = Some(as_length(val)) }
            }
            _ => return None,
        }
        at += 1;
    }
    if across.is_none() && down.is_none() {
        return None;
    }
    Some(list(alloc::vec![across.unwrap_or(percent(50.0)), down.unwrap_or(percent(50.0))]))
}
fn origin(items: &[Val]) -> Option<Val> {
    position(&items[..items.len().min(2)])
}
fn background_size(items: &[Val]) -> Option<Val> {
    let good = matches!(items, [Val::Word(w::cover | w::contain)]) || matches!(items.len(), 1 | 2) && items.iter().all(|item| item.is(w::auto) || is_length(item, false));
    if good { whole(&items.iter().map(|item| if item.word().is_some() { item.clone() } else { as_length(item) }).collect::<Vec<_>>()) } else { None }
}
fn repeat(items: &[Val]) -> Option<Val> {
    let good = matches!(items.len(), 1 | 2) && items.iter().all(|item| matches!(item, Val::Word(w::repeat | w::repeat_x | w::repeat_y | w::no_repeat | w::space | w::round)));
    if good { whole(items) } else { None }
}
fn which_box(items: &[Val]) -> Option<Val> {
    one(items).filter(|val| val.word().is_some_and(|word| BOXES.contains(&word))).cloned()
}
fn mask_mode(items: &[Val]) -> Option<Val> {
    one(items).filter(|val| matches!(val, Val::Word(w::alpha | w::luminance | w::match_source))).cloned()
}
fn mask_clip(items: &[Val]) -> Option<Val> {
    if one(items)?.is(w::no_clip) { Some(Val::Word(w::no_clip)) } else { which_box(items) }
}
/// Как маска соединяется с теми, что под ней. У старого имени свойства слова другие.
fn composite(items: &[Val]) -> Option<Val> {
    let word = match one(items)?.word()? {
        w::source_over => w::add,
        w::source_in => w::intersect,
        w::source_out => w::subtract,
        w::xor => w::exclude,
        word @ (w::add | w::intersect | w::subtract | w::exclude) => word,
        _ => return None,
    };
    Some(Val::Word(word))
}
/// Тень: `inset`? сдвиг вправо, вниз, размытие, расширение, цвет. В ответе все части на своих местах.
fn shadow(items: &[Val]) -> Option<Val> {
    if let [Val::Word(w::none)] = items {
        return Some(Val::Word(w::none));
    }
    let (mut numbers, mut tint, mut inner) = (Vec::new(), None, false);
    for item in items {
        if item.is(w::inset) {
            inner = true;
        } else if is_length(item, true) {
            numbers.push(as_length(item));
        } else {
            tint = Some(as_color(item)?);
        }
    }
    if numbers.len() < 2 || numbers.len() > 4 {
        return None;
    }
    numbers.resize(4, ZERO);
    numbers.push(tint.unwrap_or(Val::Word(w::current)));
    if inner {
        numbers.push(Val::Word(w::inset));
    }
    Some(list(numbers))
}
fn alignment(items: &[Val], words: &[Word]) -> Option<Val> {
    let items: Vec<Val> = items.iter().filter(|item| !matches!(item, Val::Word(w::safe | w::unsafe_ | w::first | w::last))).cloned().collect();
    one(&items).filter(|val| val.word().is_some_and(|word| words.contains(&word))).cloned()
}
fn align_items(items: &[Val]) -> Option<Val> {
    alignment(items, ALIGN_ITEMS)
}
fn align_self(items: &[Val]) -> Option<Val> {
    alignment(items, ALIGN_SELF)
}
fn align_content(items: &[Val]) -> Option<Val> {
    alignment(items, ALIGN_CONTENT)
}
fn decoration(items: &[Val]) -> Option<Val> {
    let good = items.iter().all(|item| matches!(item, Val::Word(w::none | w::underline | w::overline | w::line_through | w::blink)));
    if good { whole(items) } else { None }
}
fn functions(items: &[Val]) -> Option<Val> {
    let good = matches!(items, [Val::Word(w::none)]) || items.iter().all(|item| matches!(item, Val::Func(_) | Val::Url(_)));
    if good { whole(items) } else { None }
}

// ───────── Сокращения ─────────

pub const MARGIN: [Prop; 4] = [p::margin_top, p::margin_right, p::margin_bottom, p::margin_left];
pub const PADDING: [Prop; 4] = [p::padding_top, p::padding_right, p::padding_bottom, p::padding_left];
const INSET: [Prop; 4] = [p::top, p::right, p::bottom, p::left];
pub const BORDER_WIDTH: [Prop; 4] = [p::border_top_width, p::border_right_width, p::border_bottom_width, p::border_left_width];
pub const BORDER_STYLE: [Prop; 4] = [p::border_top_style, p::border_right_style, p::border_bottom_style, p::border_left_style];
pub const BORDER_COLOR: [Prop; 4] = [p::border_top_color, p::border_right_color, p::border_bottom_color, p::border_left_color];
pub const RADIUS: [Prop; 4] = [p::border_top_left_radius, p::border_top_right_radius, p::border_bottom_right_radius, p::border_bottom_left_radius];

/// Из каких полных свойств состоит сокращённое.
pub fn parts_of(prop: Prop) -> &'static [Prop] {
    match prop {
        p::margin => &MARGIN,
        p::padding => &PADDING,
        p::inset => &INSET,
        p::margin_inline => &[p::margin_left, p::margin_right],
        p::margin_block => &[p::margin_top, p::margin_bottom],
        p::padding_inline => &[p::padding_left, p::padding_right],
        p::padding_block => &[p::padding_top, p::padding_bottom],
        p::inset_inline => &[p::left, p::right],
        p::inset_block => &[p::top, p::bottom],
        p::border_width => &BORDER_WIDTH,
        p::border_style => &BORDER_STYLE,
        p::border_color => &BORDER_COLOR,
        p::border => &[
            p::border_top_width, p::border_right_width, p::border_bottom_width, p::border_left_width, p::border_top_style, p::border_right_style, p::border_bottom_style,
            p::border_left_style, p::border_top_color, p::border_right_color, p::border_bottom_color, p::border_left_color,
        ],
        p::border_top => &[p::border_top_width, p::border_top_style, p::border_top_color],
        p::border_right => &[p::border_right_width, p::border_right_style, p::border_right_color],
        p::border_bottom => &[p::border_bottom_width, p::border_bottom_style, p::border_bottom_color],
        p::border_left => &[p::border_left_width, p::border_left_style, p::border_left_color],
        p::border_inline => &[p::border_left_width, p::border_right_width, p::border_left_style, p::border_right_style, p::border_left_color, p::border_right_color],
        p::border_block => &[p::border_top_width, p::border_bottom_width, p::border_top_style, p::border_bottom_style, p::border_top_color, p::border_bottom_color],
        p::border_radius => &RADIUS,
        p::background => &[
            p::background_color, p::background_image, p::background_position, p::background_size, p::background_repeat, p::background_origin, p::background_clip, p::background_attachment,
        ],
        p::background_position_x | p::background_position_y => &[p::background_position],
        p::font => &[p::font_style, p::font_variant, p::font_weight, p::font_stretch, p::font_size, p::line_height, p::font_family],
        p::flex => &[p::flex_grow, p::flex_shrink, p::flex_basis],
        p::flex_flow => &[p::flex_direction, p::flex_wrap],
        p::gap => &[p::row_gap, p::column_gap],
        p::overflow => &[p::overflow_x, p::overflow_y],
        p::outline => &[p::outline_width, p::outline_style, p::outline_color],
        p::list_style => &[p::list_style_type, p::list_style_position, p::list_style_image],
        p::text_decoration => &[p::text_decoration_line, p::text_decoration_style, p::text_decoration_color, p::text_decoration_thickness],
        p::grid_area => &[p::grid_row_start, p::grid_column_start, p::grid_row_end, p::grid_column_end],
        p::grid_row => &[p::grid_row_start, p::grid_row_end],
        p::grid_column => &[p::grid_column_start, p::grid_column_end],
        p::grid_template => &[p::grid_template_rows, p::grid_template_columns, p::grid_template_areas],
        p::grid => &[p::grid_template_rows, p::grid_template_columns, p::grid_template_areas, p::grid_auto_flow, p::grid_auto_rows, p::grid_auto_columns],
        p::place_items => &[p::align_items, p::justify_items],
        p::place_content => &[p::align_content, p::justify_content],
        p::place_self => &[p::align_self, p::justify_self],
        p::animation => &[
            p::animation_name, p::animation_duration, p::animation_timing, p::animation_delay, p::animation_iteration, p::animation_direction, p::animation_fill, p::animation_state,
        ],
        p::transition => &[p::transition_property, p::transition_duration, p::transition_timing, p::transition_delay],
        p::mask => &[p::mask_image, p::mask_position, p::mask_size, p::mask_repeat, p::mask_origin, p::mask_clip, p::mask_composite, p::mask_mode],
        _ => &[],
    }
}
/// Прочитать значение. На старых страницах (`old`) размеры пишут без единиц, а цвета — без решётки: `width: 100; color: ff0000`.
pub fn read(prop: Prop, text: &str, old: bool) -> Option<Vec<Val>> {
    if !old {
        return crate::css::value::parse(text);
    }
    const COLORS: &[Prop] = &[p::color, p::background_color, p::border_color, p::border_top_color, p::border_right_color, p::border_bottom_color, p::border_left_color];
    const SIZES: &[Prop] = &[
        p::width, p::height, p::min_width, p::min_height, p::max_width, p::max_height, p::top, p::right, p::bottom, p::left, p::margin, p::margin_top, p::margin_right, p::margin_bottom, p::margin_left, p::padding,
        p::padding_top, p::padding_right, p::padding_bottom, p::padding_left, p::border_width, p::border_top_width, p::border_right_width, p::border_bottom_width, p::border_left_width, p::border_spacing, p::font_size,
        p::letter_spacing, p::word_spacing, p::text_indent, p::vertical_align, p::background_position,
    ];
    if COLORS.contains(&prop) && matches!(text.len(), 3 | 6) && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return crate::css::value::parse(&alloc::format!("#{text}"));
    }
    let items = crate::css::value::parse(text)?;
    Some(if SIZES.contains(&prop) { items.into_iter().map(|item| if let Val::Num(number) = item { crate::css::value::px(number) } else { item }).collect() } else { items })
}
pub type Out<'a> = dyn FnMut(Prop, Val) + 'a;
/// Разложить значение по полным свойствам. `None` — так писать нельзя, и всё объявление пропадает.
pub fn expand(prop: Prop, items: &[Val], out: &mut Out) -> Option<()> {
    if !prop.is_short() {
        out(prop, check(prop, items)?);
        return Some(());
    }
    if let [Val::Word(word @ (w::inherit | w::initial | w::unset | w::revert | w::revert_layer))] = items {
        if prop == p::all {
            for long in Prop::longs().filter(|long| !matches!(*long, p::direction | p::unicode_bidi)) {
                out(long, Val::Word(*word));
            }
        }
        for long in parts_of(prop) {
            out(*long, Val::Word(*word));
        }
        return Some(());
    }
    let longs = parts_of(prop);
    match prop {
        p::margin | p::padding | p::inset | p::border_width | p::border_style | p::border_color => sides(longs, items, out)?,
        p::margin_inline | p::margin_block | p::padding_inline | p::padding_block | p::inset_inline | p::inset_block | p::gap | p::overflow | p::place_items | p::place_content | p::place_self => {
            if items.is_empty() || items.len() > 2 {
                return None;
            }
            let (first, second) = (&items[0], items.get(1).unwrap_or(&items[0]));
            let (first, second) = (check(longs[0], core::slice::from_ref(first))?, check(longs[1], core::slice::from_ref(second))?);
            out(longs[0], first);
            out(longs[1], second);
        }
        p::border | p::border_top | p::border_right | p::border_bottom | p::border_left | p::border_inline | p::border_block => {
            let each = longs.len() / 3;
            let found = pick(&[longs[0], longs[each], longs[2 * each]], items)?;
            for (index, long) in longs.iter().enumerate() {
                out(*long, found[index / each].clone());
            }
        }
        p::outline | p::list_style | p::text_decoration | p::flex_flow => {
            let mut found = pick(longs, items)?;
            // `list-style: none` убирает значок, а не картинку.
            if prop == p::list_style && items.contains(&Val::Word(w::none)) {
                found[0] = Val::Word(w::none);
            }
            for (long, val) in longs.iter().zip(found) {
                out(*long, val);
            }
        }
        p::border_radius => {
            let mut halves = items.split(|item| *item == SLASH);
            let (across, down) = (halves.next()?, halves.next());
            let side = |items: &[Val], index: usize| match (items.len(), index) {
                (0, _) | (5.., _) => None,
                (1, _) => items.first(),
                (2, _) => items.get(index % 2),
                (3, 3) => items.get(1),
                _ => items.get(index),
            }
            .cloned();
            let mut ready = Vec::new();
            for (index, long) in longs.iter().enumerate() {
                let mut one = alloc::vec![side(across, index)?];
                if let Some(down) = down {
                    one.push(side(down, index)?);
                }
                ready.push((*long, check(*long, &one)?));
            }
            ready.into_iter().for_each(|(long, val)| out(long, val));
        }
        p::flex => flex(items, out)?,
        p::font => font(items, out)?,
        p::background => background(items, out)?,
        p::mask => {
            let (mut layers, mut modes, mut ways) = (Vec::new(), Vec::new(), Vec::new());
            for layer in items.split(|item| *item == COMMA) {
                // Слова, которых у фона нет: как соединять маски и что в них считать прозрачностью.
                let (mut mode, mut way, mut rest) = (Val::Word(w::match_source), Val::Word(w::add), Vec::new());
                for item in layer {
                    let one = core::slice::from_ref(item);
                    if let Some(found) = mask_mode(one) {
                        mode = found;
                    } else if let Some(found) = composite(one) {
                        way = found;
                    } else {
                        rest.push(item.clone());
                    }
                }
                let boxed = rest.iter().any(|item| which_box(core::slice::from_ref(item)).is_some());
                let mut layer = if rest.is_empty() { layer_parts(&[Val::Word(w::none)])? } else { layer_parts(&rest)? };
                if !boxed {
                    layer.origin = Val::Word(w::border_box);
                }
                layers.push(layer);
                modes.push(mode);
                ways.push(way);
            }
            join(p::mask_origin, layers.iter().map(|layer| layer.origin.clone()), out);
            join(p::mask_clip, layers.iter().map(|layer| layer.clip.clone()), out);
            join(p::mask_composite, ways.into_iter(), out);
            join(p::mask_mode, modes.into_iter(), out);
            join(p::mask_image, layers.iter().map(|layer| layer.image.clone()), out);
            join(p::mask_position, layers.iter().map(|layer| layer.position.clone()), out);
            join(p::mask_size, layers.iter().map(|layer| layer.size.clone()), out);
            join(p::mask_repeat, layers.iter().map(|layer| layer.repeat.clone()), out);
        }
        p::background_position_x => out(p::background_position, position(&[items.first()?.clone(), Val::Dim(0.0, Unit::Percent)])?),
        p::background_position_y => out(p::background_position, position(&[Val::Dim(0.0, Unit::Percent), items.first()?.clone()])?),
        p::grid_area | p::grid_row | p::grid_column => {
            let lines: Vec<&[Val]> = items.split(|item| *item == SLASH).collect();
            if lines.len() > longs.len() {
                return None;
            }
            // Чего не назвали: имя области повторяется, число — нет.
            let line = |index: usize| -> Option<Val> {
                let source = match lines.get(index) {
                    Some(line) => return whole(line),
                    None => lines.get(if longs.len() == 2 { 0 } else { index.saturating_sub(2) }).or(lines.first())?,
                };
                Some(if let [Val::Name(name)] = source { Val::Name(name.clone()) } else { Val::Word(w::auto) })
            };
            for (index, long) in longs.iter().enumerate() {
                out(*long, line(index)?);
            }
        }
        p::grid_template | p::grid => grid(prop, items, out)?,
        p::transition => {
            let mut lists: [Vec<Val>; 4] = Default::default();
            for one in items.split(|item| *item == COMMA) {
                let (mut property, mut times, mut timing) = (Val::Word(w::all), Vec::new(), Val::Word(w::ease));
                for item in one {
                    match item {
                        Val::Dim(_, Unit::Second) => times.push(item.clone()),
                        Val::Word(word) if is_timing(*word) => timing = item.clone(),
                        Val::Func(func) if matches!(func.name, w::cubic_bezier | w::steps | w::linear) => timing = item.clone(),
                        Val::Word(w::allow_discrete | w::normal) => {}
                        Val::Word(word) => property = Val::Name(word.text().into()),
                        Val::Name(_) => property = item.clone(),
                        _ => return None,
                    }
                }
                let zero = Val::Dim(0.0, Unit::Second);
                if let Val::Name(name) = &property {
                    match &**name {
                        "all" => property = Val::Word(w::all),
                        "none" => property = Val::Word(w::none),
                        _ => {}
                    }
                }
                for (list, val) in lists.iter_mut().zip([property, times.first().unwrap_or(&zero).clone(), timing, times.get(1).unwrap_or(&zero).clone()]) {
                    list.push(val);
                }
            }
            for (long, list) in longs.iter().zip(lists) {
                join(*long, list.into_iter(), out);
            }
        }
        p::animation => {
            let mut lists: [Vec<Val>; 8] = Default::default();
            for one in items.split(|item| *item == COMMA) {
                let zero = Val::Dim(0.0, Unit::Second);
                let mut found = [Val::Word(w::none), zero.clone(), Val::Word(w::ease), zero, Val::Num(1.0), Val::Word(w::normal), Val::Word(w::none), Val::Word(w::running)];
                let (mut times, mut named) = (0, false);
                for item in one {
                    let place = match item {
                        Val::Dim(_, Unit::Second) => {
                            times += 1;
                            if times == 1 { 1 } else { 3 }
                        }
                        Val::Num(_) | Val::Word(w::infinite) => 4,
                        Val::Word(word) if is_timing(*word) => 2,
                        Val::Func(func) if matches!(func.name, w::cubic_bezier | w::steps | w::linear) => 2,
                        Val::Word(w::normal | w::reverse | w::alternate | w::alternate_reverse) => 5,
                        Val::Word(w::none | w::forwards | w::backwards | w::both) if found[6] == Val::Word(w::none) && !item.is(w::none) => 6,
                        Val::Word(w::running | w::paused) => 7,
                        Val::Name(_) | Val::Text(_) | Val::Word(_) if !named => {
                            named = true;
                            0
                        }
                        _ => return None,
                    };
                    found[place] = if let (0, Val::Word(word)) = (place, item) && *word != w::none { Val::Name(word.text().into()) } else { item.clone() };
                }
                for (list, val) in lists.iter_mut().zip(found) {
                    list.push(val);
                }
            }
            for (long, list) in longs.iter().zip(lists) {
                join(*long, list.into_iter(), out);
            }
        }
        _ => return None,
    }
    Some(())
}
fn is_timing(word: Word) -> bool {
    matches!(word, w::linear | w::ease | w::ease_in | w::ease_out | w::ease_in_out | w::step_start | w::step_end)
}
fn join(prop: Prop, layers: impl Iterator<Item = Val>, out: &mut Out) {
    let mut layers: Vec<Val> = layers.collect();
    out(prop, if layers.len() == 1 { layers.remove(0) } else { Val::Commas(layers.into()) });
}
fn sides(longs: &[Prop], items: &[Val], out: &mut Out) -> Option<()> {
    let index: [usize; 4] = match items.len() {
        1 => [0, 0, 0, 0],
        2 => [0, 1, 0, 1],
        3 => [0, 1, 2, 1],
        4 => [0, 1, 2, 3],
        _ => return None,
    };
    let mut ready = Vec::with_capacity(4);
    for (long, at) in longs.iter().zip(index) {
        ready.push(check(*long, core::slice::from_ref(&items[at]))?);
    }
    longs.iter().zip(ready).for_each(|(long, val)| out(*long, val));
    Some(())
}
/// Части в любом порядке: каждая достаётся первому свойству, которому подходит. Остальные свойства получают исходные значения.
fn pick(longs: &[Prop], items: &[Val]) -> Option<Vec<Val>> {
    let mut found: Vec<Option<Val>> = alloc::vec![None; longs.len()];
    'items: for item in items {
        for (long, place) in longs.iter().zip(&mut found) {
            if let Some(val) = check(*long, core::slice::from_ref(item)) {
                match place {
                    None => *place = Some(val),
                    // `underline overline` — две линии одного свойства.
                    Some(old) if *long == p::text_decoration_line => *old = list(old.parts().iter().cloned().chain([val]).collect()),
                    Some(_) => continue,
                }
                continue 'items;
            }
        }
        return None;
    }
    Some(longs.iter().zip(found).map(|(long, val)| val.unwrap_or_else(|| initial(*long))).collect())
}
pub fn initial(prop: Prop) -> Val {
    let Some(about) = about(prop) else { return Val::Word(w::none) };
    let items = parse(about.initial).unwrap_or_default();
    check(prop, &items).or_else(|| whole(&items)).unwrap_or(Val::Word(w::none))
}
fn flex(items: &[Val], out: &mut Out) -> Option<()> {
    let (mut numbers, mut basis) = (Vec::new(), None);
    match items {
        [Val::Word(w::none)] => (numbers, basis) = (alloc::vec![0.0, 0.0], Some(Val::Word(w::auto))),
        [Val::Word(w::auto)] => (numbers, basis) = (alloc::vec![1.0, 1.0], Some(Val::Word(w::auto))),
        _ => {
            for item in items {
                match item {
                    Val::Num(number) if numbers.len() < 2 => numbers.push(*number),
                    _ => basis = Some(check(p::flex_basis, core::slice::from_ref(item))?),
                }
            }
        }
    }
    // Число без размера значит «делить всё место», а размер без чисел — «начать с него».
    let basis = basis.unwrap_or(Val::Dim(0.0, Unit::Percent));
    out(p::flex_grow, Val::Num(numbers.first().copied().unwrap_or(1.0)));
    out(p::flex_shrink, Val::Num(numbers.get(1).copied().unwrap_or(1.0)));
    out(p::flex_basis, basis);
    Some(())
}
fn font(items: &[Val], out: &mut Out) -> Option<()> {
    if let [Val::Word(word)] = items {
        // Системные шрифты: `caption`, `menu`.
        let _ = word;
        return None;
    }
    let (mut style, mut variant, mut weight, mut stretch) = (Val::Word(w::normal), Val::Word(w::normal), Val::Num(400.0), Val::Dim(100.0, Unit::Percent));
    let mut at = 0;
    loop {
        match items.get(at)? {
            Val::Word(w::normal) => {}
            val @ Val::Word(w::italic | w::oblique) => style = val.clone(),
            val @ Val::Word(w::small_caps) => variant = val.clone(),
            val @ Val::Word(w::condensed | w::expanded | w::semi_condensed | w::semi_expanded | w::extra_condensed | w::extra_expanded | w::ultra_condensed | w::ultra_expanded) => stretch = val.clone(),
            val if font_weight(core::slice::from_ref(val)).is_some() => weight = font_weight(core::slice::from_ref(val))?,
            _ => break,
        }
        at += 1;
    }
    let size = check(p::font_size, core::slice::from_ref(items.get(at)?))?;
    at += 1;
    let mut line = Val::Word(w::normal);
    if items.get(at) == Some(&SLASH) {
        line = line_height(core::slice::from_ref(items.get(at + 1)?))?;
        at += 2;
    }
    let family = families(&items[at..])?;
    for (prop, val) in [
        (p::font_style, style),
        (p::font_variant, variant),
        (p::font_weight, weight),
        (p::font_stretch, stretch),
        (p::font_size, size),
        (p::line_height, line),
        (p::font_family, family),
    ] {
        out(prop, val);
    }
    Some(())
}
struct Layer {
    image: Val,
    position: Val,
    size: Val,
    repeat: Val,
    origin: Val,
    clip: Val,
    color: Option<Val>,
}
fn layer_parts(items: &[Val]) -> Option<Layer> {
    let mut layer = Layer {
        image: Val::Word(w::none),
        position: list(alloc::vec![Val::Dim(0.0, Unit::Percent), Val::Dim(0.0, Unit::Percent)]),
        size: Val::Word(w::auto),
        repeat: Val::Word(w::repeat),
        origin: Val::Word(w::padding_box),
        clip: Val::Word(w::border_box),
        color: None,
    };
    let (mut places, mut sizes, mut repeats, mut boxes, mut after_slash) = (Vec::new(), Vec::new(), Vec::new(), 0, false);
    if items.is_empty() {
        return None;
    }
    for item in items {
        if *item == SLASH {
            after_slash = true;
        } else if let Some(found) = image(core::slice::from_ref(item)) {
            layer.image = found;
        } else if let Some(found) = as_color(item) {
            layer.color = Some(found);
        } else if repeat(core::slice::from_ref(item)).is_some() {
            repeats.push(item.clone());
        } else if which_box(core::slice::from_ref(item)).is_some() {
            boxes += 1;
            if boxes == 1 {
                layer.origin = if item.is(w::text) { Val::Word(w::border_box) } else { item.clone() };
            }
            layer.clip = item.clone();
        } else if after_slash && sizes.len() < 2 && (item.is(w::auto) || item.is(w::cover) || item.is(w::contain) || is_length(item, false)) {
            sizes.push(item.clone());
        } else if matches!(item, Val::Word(w::scroll | w::fixed | w::local)) {
        } else {
            places.push(item.clone());
        }
    }
    if !places.is_empty() {
        layer.position = position(&places)?;
    }
    if !sizes.is_empty() {
        layer.size = background_size(&sizes)?;
    }
    if !repeats.is_empty() {
        layer.repeat = repeat(&repeats)?;
    }
    Some(layer)
}
fn background(items: &[Val], out: &mut Out) -> Option<()> {
    let layers: Option<Vec<Layer>> = items.split(|item| *item == COMMA).map(layer_parts).collect();
    let layers = layers?;
    // Цвет бывает только у последнего слоя: он лежит под всеми.
    out(p::background_color, layers.last()?.color.clone().unwrap_or(Val::Color(color::CLEAR)));
    join(p::background_image, layers.iter().map(|layer| layer.image.clone()), out);
    join(p::background_position, layers.iter().map(|layer| layer.position.clone()), out);
    join(p::background_size, layers.iter().map(|layer| layer.size.clone()), out);
    join(p::background_repeat, layers.iter().map(|layer| layer.repeat.clone()), out);
    join(p::background_origin, layers.iter().map(|layer| layer.origin.clone()), out);
    join(p::background_clip, layers.iter().map(|layer| layer.clip.clone()), out);
    out(p::background_attachment, Val::Word(w::scroll));
    Some(())
}
/// `grid-template: "a b" 40px "c d" 1fr / 1fr 2fr` и `grid-template: строки / столбцы`.
fn grid(prop: Prop, items: &[Val], out: &mut Out) -> Option<()> {
    let none = Val::Word(w::none);
    let mut halves = items.split(|item| *item == SLASH);
    let (rows, columns) = (halves.next()?, halves.next());
    if prop == p::grid {
        out(p::grid_auto_flow, Val::Word(w::row));
        out(p::grid_auto_rows, Val::Word(w::auto));
        out(p::grid_auto_columns, Val::Word(w::auto));
    }
    let areas: Vec<Val> = rows.iter().filter(|item| matches!(item, Val::Text(_))).cloned().collect();
    if areas.is_empty() {
        out(p::grid_template_rows, whole(rows)?);
        out(p::grid_template_areas, none.clone());
    } else {
        // Высота строки стоит после её рисунка; не стоит — сама по содержимому.
        let mut sizes: Vec<Val> = Vec::new();
        let mut wait = false;
        for item in rows {
            if let Val::Text(_) = item {
                if wait {
                    sizes.push(Val::Word(w::auto));
                }
                wait = true;
            } else {
                sizes.push(item.clone());
                wait = false;
            }
        }
        if wait {
            sizes.push(Val::Word(w::auto));
        }
        out(p::grid_template_rows, whole(&sizes)?);
        out(p::grid_template_areas, whole(&areas)?);
    }
    out(p::grid_template_columns, columns.map_or(Some(none), whole)?);
    Some(())
}
pub type Shared = Rc<[(Prop, Val)]>;

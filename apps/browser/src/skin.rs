//! Цвета панели и своих страниц. Создано tools/skin.py из design/look.json — не править руками.
//!
//! Цвета тёмной и светлой тем описаны в design/DESIGN.md.

/// Цвета записаны так: 0xRRGGBB.
pub struct Skin {
    pub navy: u32,
    pub panel: u32,
    pub edge: u32,
    pub mint: u32,
    pub amber: u32,
    pub ui_text: u32,
    pub ui_muted: u32,
    pub suggestion_title: u32,
    pub suggestion_url: u32,
    pub disabled: u32,
    pub hover: u32,
    pub pressed: u32,
    pub selection: u32,
    pub selection_text: u32,
    pub selection_caret: u32,
    pub globe_rest_bg: u32,
    pub globe_rest: u32,
    pub globe_bg: u32,
    pub globe: u32,
    pub globe_group_alpha: bool,
    pub globe_border: bool,
    pub plate_border: bool,
    pub state_border: bool,
    pub scroll_track: u32,
    pub scroll_thumb: u32,
    pub scroll_drag: u32,
    pub download_track: u32,
    pub error: u32,
    /// Фон своих страниц: таким окно остаётся, пока не придёт первая страница.
    pub paper: u32,
}
static DARK: Skin = Skin {
    navy: 0x102831,
    panel: 0x213C4A,
    edge: 0x395963,
    mint: 0x73DFC6,
    amber: 0xF7BE73,
    ui_text: 0xEFF7EF,
    ui_muted: 0xB5C7CE,
    suggestion_title: 0xB5C7CE,
    suggestion_url: 0x73DFC6,
    disabled: 0x637584,
    hover: 0x315563,
    pressed: 0x395D63,
    selection: 0x316D73,
    selection_text: 0xEFF7EF,
    selection_caret: 0x73DFC6,
    globe_rest_bg: 0x102831,
    globe_rest: 0x73DFC6,
    globe_bg: 0x102831,
    globe: 0x73DFC6,
    globe_group_alpha: false,
    globe_border: false,
    plate_border: false,
    state_border: false,
    scroll_track: 0xE7EBDE,
    scroll_thumb: 0x526973,
    scroll_drag: 0x086D73,
    download_track: 0x395963,
    error: 0xF7BE73,
    paper: 0x102831,
};
static LIGHT: Skin = Skin {
    navy: 0xEFEBDE,
    panel: 0xC5E3D6,
    edge: 0x637984,
    mint: 0x08655A,
    amber: 0x944500,
    ui_text: 0x102831,
    ui_muted: 0x425D63,
    suggestion_title: 0x102831,
    suggestion_url: 0x425D63,
    disabled: 0x73868C,
    hover: 0x9CDFC6,
    pressed: 0x6BC7AD,
    selection: 0x297D73,
    selection_text: 0xFFFFF7,
    selection_caret: 0x102831,
    globe_rest_bg: 0x000008,
    globe_rest: 0xC5FFE7,
    globe_bg: 0x102831,
    globe: 0x73DFC6,
    globe_group_alpha: true,
    globe_border: true,
    plate_border: true,
    state_border: true,
    scroll_track: 0x73868C,
    scroll_thumb: 0x102831,
    scroll_drag: 0x003431,
    download_track: 0xB5C7BD,
    error: 0x9C4131,
    paper: 0xF7F3E7,
};
pub fn skin(light: bool) -> &'static Skin {
    if light { &LIGHT } else { &DARK }
}
/// Непрозрачность глобуса: в покое, под указателем и рядом с кнопками.
pub const REST: u32 = 112;
pub const HOVER: u32 = 220;
pub const OPEN: u32 = 255;
/// Цвета своих страниц: переменные CSS для обеих тем.
pub const PAGES: &str = ":root{color-scheme:light dark;--background:#f7f3e7;--card:#fffff7;--field:#fffff7;--field-edge:#637984;--field-focus:#086d73;--text:#213439;--muted:#526973;--line:#ced7d6;--primary:#102831;--primary-text:#eff7ef;--secondary:#fffff7;--secondary-text:#213439;--link:#086d73;--visited:#73558c;--error:#a54139;--error-bg:#f7dfd6}\
@media(prefers-color-scheme:dark){:root{--background:#102831;--card:#213c4a;--field:#183442;--field-edge:#73929c;--field-focus:#73dfc6;--text:#eff7ef;--muted:#b5c7ce;--line:#395963;--primary:#73dfc6;--primary-text:#102831;--secondary:#213c4a;--secondary-text:#eff7ef;--link:#73dfc6;--visited:#debaef;--error:#ffaa94;--error-bg:#4a3029}}";

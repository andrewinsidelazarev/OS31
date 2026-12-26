// Сделано из abi/*.h программой tools/rust_abi.py. Руками не править: сборка перепишет.
// Что значит каждое число и поле — написано в заголовках.
#![allow(non_camel_case_types, missing_docs)]
use core::ffi::c_void;

// ---- os_abi.h ----
pub const OS_ABI_VERSION: u32 = 7;
pub const OS_NAME_SIZE: u32 = 24;
pub const OS_PLACE_SIZE: u32 = 2304;
pub const OS_FOREVER: u32 = 0xFFFFFFFF;
pub const OS_CODE_DISCONNECT: u32 = 0xFFFFFFFF;
pub const OS_SYS_EXIT: u32 = 0;
pub const OS_SYS_LOG: u32 = 1;
pub const OS_SYS_CLOCK: u32 = 2;
pub const OS_SYS_SLEEP: u32 = 3;
pub const OS_SYS_MAP: u32 = 4;
pub const OS_SYS_UNMAP: u32 = 5;
pub const OS_SYS_THREAD: u32 = 6;
pub const OS_SYS_THREAD_EXIT: u32 = 7;
pub const OS_SYS_WAIT_WORD: u32 = 8;
pub const OS_SYS_WAKE_WORD: u32 = 9;
pub const OS_SYS_OPEN: u32 = 10;
pub const OS_SYS_CLOSE: u32 = 11;
pub const OS_SYS_CALL: u32 = 12;
pub const OS_SYS_SERVE: u32 = 13;
pub const OS_SYS_PORT: u32 = 14;
pub const OS_SYS_RECEIVE: u32 = 15;
pub const OS_SYS_FETCH: u32 = 16;
pub const OS_SYS_STORE: u32 = 17;
pub const OS_SYS_REPLY: u32 = 18;
pub const OS_SYS_POST: u32 = 19;
pub const OS_SYS_RIGHT: u32 = 20;
pub const OS_SYS_SPAWN: u32 = 21;
pub const OS_SYS_WAIT: u32 = 22;
pub const OS_SYS_KILL: u32 = 23;
pub const OS_SYS_ARGUMENTS: u32 = 24;
pub const OS_SYS_MODULE: u32 = 25;
pub const OS_SYS_MEMORY: u32 = 26;
pub const OS_SYS_RANDOM: u32 = 27;
pub const OS_SYS_PLACE: u32 = 28;
pub const OS_SYS_PROGRAM: u32 = 29;
pub const OS_SYS_TAKE: u32 = 30;
pub const OS_SYS_COUNT: u32 = 31;
pub const OS_OK: i32 = 0;
pub const OS_E_BAD_CALL: i32 = -1;
pub const OS_E_BAD_ADDRESS: i32 = -2;
pub const OS_E_BAD_VALUE: i32 = -3;
pub const OS_E_NO_MEMORY: i32 = -4;
pub const OS_E_BAD_HANDLE: i32 = -5;
pub const OS_E_ABSENT: i32 = -6;
pub const OS_E_DENIED: i32 = -7;
pub const OS_E_TIMEOUT: i32 = -8;
pub const OS_E_RESTARTED: i32 = -9;
pub const OS_E_STOPPED: i32 = -10;
pub const OS_E_TOO_BIG: i32 = -11;
pub const OS_E_FULL: i32 = -12;
pub const OS_E_NOT_FOUND: i32 = -13;
pub const OS_E_EXISTS: i32 = -14;
pub const OS_E_IO: i32 = -15;
pub const OS_E_NO_SPACE: i32 = -16;
pub const OS_E_NO_OPERATION: i32 = -17;
pub const OS_E_BAD_MODULE: i32 = -18;
pub const OS_E_CHANGED: i32 = -19;
pub const OS_E_NO_MEDIA: i32 = -20;
pub const OS_E_READ_ONLY: i32 = -21;
pub const OS_E_BUSY: i32 = -22;
pub const OS_E_NEWER: i32 = -23;
pub const OS_LOG_ERROR: u32 = 1;
pub const OS_LOG_WARNING: u32 = 2;
pub const OS_LOG_INFO: u32 = 3;
pub const OS_LOG_DEBUG: u32 = 4;
pub const OS_CALL_LIMIT: u32 = 240;
pub const OS_KIND_DRIVER: u32 = 1;
pub const OS_KIND_SERVICE: u32 = 2;
pub const OS_KIND_PROGRAM: u32 = 3;
pub const OS_EXIT_NORMAL: u32 = 0;
pub const OS_EXIT_FAULT: u32 = 1;
pub const OS_EXIT_KILLED: u32 = 2;
pub const OS_EXIT_HUNG: u32 = 3;
pub const OS_MODULE_IDLE: u32 = 0;
pub const OS_MODULE_WAITING: u32 = 1;
pub const OS_MODULE_RUNNING: u32 = 2;
pub const OS_MODULE_FAILED: u32 = 3;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_call {
    pub code: u32,
    pub arg: [u32; 4],
    pub r#in: *const c_void,
    pub in_size: u32,
    pub out: *mut c_void,
    pub out_size: u32,
    pub pass: i32,
    pub timeout_ms: u32,
    pub ret: [u32; 4],
    pub out_done: u32,
}
impl Default for os_call { fn default() -> Self { unsafe { core::mem::zeroed() } } }
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_request {
    pub token: u32,
    pub port: i32,
    pub client: u32,
    pub process: u32,
    pub code: u32,
    pub arg: [u32; 4],
    pub in_size: u32,
    pub out_size: u32,
    pub passed: i32,
    pub kind: u32,
    pub from: [u8; 24],
}
impl Default for os_request { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_request {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_launch {
    pub size: u32,
    pub rights: *const c_void,
    pub rights_size: u32,
    pub place: *const c_void,
    pub place_size: u32,
    pub process: u32,
    pub missing: [u8; 32],
}
impl Default for os_launch { fn default() -> Self { unsafe { core::mem::zeroed() } } }
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_exit {
    pub reason: u32,
    pub code: i32,
    pub address: u32,
    pub pc: u32,
}
impl Default for os_exit { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_exit {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_module_info {
    pub name: [u8; 24],
    pub kind: u32,
    pub version: u32,
    pub state: u32,
    pub starts: u32,
    pub pages: u32,
    pub threads: u32,
    pub stack_left: u32,
}
impl Default for os_module_info { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_module_info {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_memory_info {
    pub page_size: u32,
    pub pages: u32,
    pub pages_free: u32,
    pub kernel_free: u32,
    pub kernel_internal_free: u32,
}
impl Default for os_memory_info { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_memory_info {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_program_info {
    pub process: u32,
    pub version: u32,
    pub pages: u32,
    pub threads: u32,
    pub seconds: u32,
    pub name: [u8; 24],
}
impl Default for os_program_info { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_program_info {}

// ---- block.h ----
pub const BLOCK_INFO: u32 = 1;
pub const BLOCK_READ: u32 = 2;
pub const BLOCK_WRITE: u32 = 3;
pub const BLOCK_ERASE: u32 = 4;
pub const BLOCK_SYNC: u32 = 5;
pub const BLOCK_MEDIA_SHIFT: u32 = 16;
pub const BLOCK_FLAG_ERASE: u32 = 1;
pub const BLOCK_FLAG_READ_ONLY: u32 = 2;
pub const BLOCK_FLAG_REMOVABLE: u32 = 4;
pub const BLOCK_FLAG_SLOW: u32 = 8;

// ---- files.h ----
pub const FILES_OPEN: u32 = 1;
pub const FILES_CLOSE: u32 = 2;
pub const FILES_READ: u32 = 3;
pub const FILES_WRITE: u32 = 4;
pub const FILES_RESIZE: u32 = 5;
pub const FILES_SYNC: u32 = 6;
pub const FILES_STAT: u32 = 7;
pub const FILES_LIST: u32 = 8;
pub const FILES_REMOVE: u32 = 9;
pub const FILES_RENAME: u32 = 10;
pub const FILES_FOLDER: u32 = 11;
pub const FILES_VOLUME: u32 = 12;
pub const FILES_CHECK: u32 = 13;
pub const FILES_SPACE: u32 = 14;
pub const FILES_FLUSH: u32 = 15;
pub const FILES_WHERE: u32 = 16;
pub const FILES_ATTACH: u32 = 17;
pub const FILES_DETACH: u32 = 18;
pub const FILES_SET: u32 = 19;
pub const FILES_LINK: u32 = 20;
pub const FILES_REAL: u32 = 21;
pub const FILES_FOR_READ: u32 = 1;
pub const FILES_FOR_WRITE: u32 = 2;
pub const FILES_CREATE: u32 = 4;
pub const FILES_NEW: u32 = 8;
pub const FILES_EMPTY: u32 = 16;
pub const FILES_ITSELF: u32 = 32;
pub const FILES_SET_TIME: u32 = 1;
pub const FILES_SET_MARKS: u32 = 2;
pub const FILES_LATER: u32 = 1;
pub const FILES_IS_FILE: u32 = 1;
pub const FILES_IS_FOLDER: u32 = 2;
pub const FILES_IS_LINK: u32 = 3;
pub const FILES_KIND: u32 = 15;
pub const FILES_READ_ONLY: u32 = 16;
pub const FILES_HIDDEN: u32 = 32;
pub const FILES_SYSTEM: u32 = 64;
pub const FILES_VOLUME_UNKNOWN: u32 = 0;
pub const FILES_VOLUME_READY: u32 = 1;
pub const FILES_VOLUME_EMPTY: u32 = 2;
pub const FILES_VOLUME_STRANGE: u32 = 3;
pub const FILES_LITTLEFS: u32 = 1;
pub const FILES_FAT12: u32 = 2;
pub const FILES_FAT16: u32 = 3;
pub const FILES_FAT32: u32 = 4;
pub const FILES_EXFAT: u32 = 5;
pub const FILES_VOLUME_READ_ONLY: u32 = 1;
pub const FILES_VOLUME_REMOVABLE: u32 = 2;
pub const FILES_VOLUME_SLOW: u32 = 4;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct files_entry {
    pub size: u16,
    pub r#type: u16,
    pub bytes: [u32; 2],
    pub modified: u32,
    pub name: [u8; 0],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct files_volume {
    pub state: u32,
    pub system: u32,
    pub flags: u32,
    pub kbytes: u32,
    pub name: [u8; 32],
    pub label: [u8; 48],
    pub device: [u8; 48],
}
impl Default for files_volume { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for files_volume {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct files_piece {
    pub block: u32,
    pub count: u32,
}
impl Default for files_piece { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for files_piece {}

// ---- settings.h ----
pub const SETTINGS_GET: u32 = 1;
pub const SETTINGS_SET: u32 = 2;
pub const SETTINGS_REMOVE: u32 = 3;
pub const SETTINGS_LIST: u32 = 4;
pub const SETTINGS_WATCH: u32 = 5;
pub const SETTINGS_SECRET: u32 = 1;
pub const SETTINGS_CHANGED: u32 = 1;
pub const SETTINGS_KEY_SIZE: u32 = 64;
pub const SETTINGS_VALUE_SIZE: u32 = 1024;

// ---- evo.h ----
pub const EVO_STATE: u32 = 1;
pub const EVO_WATCH: u32 = 2;
pub const EVO_ORDER: u32 = 3;
pub const EVO_READ: u32 = 4;
pub const EVO_WRITE: u32 = 5;
pub const EVO_INPUT: u32 = 6;
pub const EVO_CHANGED: u32 = 1;
pub const EVO_SD: u32 = 0;
pub const EVO_NEMO_MASTER: u32 = 1;
pub const EVO_NEMO_SLAVE: u32 = 2;
pub const EVO_SERIAL: u32 = 3;
pub const EVO_SMUC_MASTER: u32 = 4;
pub const EVO_SMUC_SLAVE: u32 = 5;
pub const EVO_SD2: u32 = 6;
pub const EVO_DEVICES: u32 = 7;
pub const EVO_SECTOR: u32 = 512;
pub const EVO_SECTORS: u32 = 15;
pub const EVO_ANSWER: u32 = 513;
pub const EVO_ORDER_READ: u32 = 202;
pub const EVO_ORDER_WRITE: u32 = 203;
pub const EVO_ORDER_SYNC: u32 = 204;
pub const EVO_ORDER_INFO: u32 = 205;
pub const EVO_ORDER_CELLS_GET: u32 = 206;
pub const EVO_ORDER_CELLS_SET: u32 = 207;
pub const EVO_ORDER_PORTS: u32 = 208;
pub const EVO_ORDER_SOUND_OPEN: u32 = 209;
pub const EVO_ORDER_SOUND_PUT: u32 = 210;
pub const EVO_ORDER_SOUND_CONTROL: u32 = 211;
pub const EVO_ORDER_SCREEN: u32 = 212;
pub const EVO_ORDER_RUN_WC: u32 = 213;
pub const EVO_ORDER_TEXT: u32 = 214;
pub const EVO_ORDER_PUT: u32 = 215;
pub const EVO_ORDER_FETCH: u32 = 216;
pub const EVO_ORDER_CALL: u32 = 217;
pub const EVO_ORDER_START: u32 = 218;
pub const EVO_PROGRAMS_SINCE: u32 = 3;
pub const EVO_OK: u32 = 0;
pub const EVO_E_TIMEOUT: u32 = 1;
pub const EVO_E_SUM: u32 = 2;
pub const EVO_E_SESSION: u32 = 3;
pub const EVO_E_PARAM: u32 = 4;
pub const EVO_E_READ_ONLY: u32 = 5;
pub const EVO_E_CHANGED: u32 = 6;
pub const EVO_E_VERIFY: u32 = 7;
pub const EVO_E_MEMORY: u32 = 8;
pub const EVO_E_CLOCK: u32 = 9;
pub const EVO_E_NO_DEVICE: u32 = 209;
pub const EVO_E_COUNT: u32 = 210;
pub const EVO_E_NO_DMA: u32 = 211;
pub const EVO_E_PULL: u32 = 212;
pub const EVO_E_ORDER: u32 = 213;
pub const EVO_E_WAIT: u32 = 214;
pub const EVO_E_FULL: u32 = 215;
pub const EVO_E_WC_FILE: u32 = 216;
pub const EVO_E_SD_SILENT: u32 = 225;
pub const EVO_E_SD_ANSWER: u32 = 226;
pub const EVO_E_SD_RANGE: u32 = 227;
pub const EVO_E_IDE_SILENT: u32 = 241;
pub const EVO_E_IDE_ANSWER: u32 = 242;
pub const EVO_E_IDE_RANGE: u32 = 243;
pub const EVO_CARD_AY: u32 = 1;
pub const EVO_CARD_FM: u32 = 2;
pub const EVO_CARD_SAA: u32 = 4;
pub const EVO_CARD_OPL4: u32 = 8;
pub const EVO_CARD_GS: u32 = 16;
pub const EVO_SOUND_STOP: u32 = 0;
pub const EVO_SOUND_PLAY: u32 = 1;
pub const EVO_SOUND_PAUSE: u32 = 2;
pub const EVO_SOUND_ASK: u32 = 3;
pub const EVO_SOUND_CLOSED: u32 = 0;
pub const EVO_SOUND_PAUSED: u32 = 1;
pub const EVO_SOUND_PLAYING: u32 = 2;
pub const EVO_SOUND_FINISHED: u32 = 3;
pub const EVO_SOUND_BAD: u32 = 4;

// ---- evo_spi.h ----
pub const EVO_SPI_WAIT: u32 = 1;
pub const EVO_SPI_PUT: u32 = 2;
pub const EVO_SPI_SEND: u32 = 3;
pub const EVO_SPI_LISTEN: u32 = 4;
pub const EVO_SPI_TAKE: u32 = 5;
pub const EVO_SPI_DROP: u32 = 6;
pub const EVO_SPI_INFO: u32 = 7;
pub const EVO_SPI_STATE: u32 = 60;
pub const EVO_SPI_SENT: u32 = 1;
pub const EVO_SPI_GOT: u32 = 2;
pub const EVO_SPI_SENDING: u32 = 1;
pub const EVO_SPI_LISTENING: u32 = 2;
pub const EVO_SPI_BUFFER: u32 = 64;
pub const EVO_SPI_BLOCK: u32 = 8196;

// ---- input.h ----
pub const INPUT_LISTEN: u32 = 1;
pub const INPUT_DEVICES: u32 = 2;
pub const INPUT_LANGUAGE: u32 = 3;
pub const INPUT_ATTACH: u32 = 4;
pub const INPUT_DETACH: u32 = 5;
pub const INPUT_FEED: u32 = 6;
pub const INPUT_LAYOUTS: u32 = 7;
pub const INPUT_WATCH: u32 = 8;
pub const INPUT_KEYBOARD: u32 = 1;
pub const INPUT_MOUSE: u32 = 2;
pub const INPUT_JOYSTICK: u32 = 3;
pub const INPUT_GAMEPAD: u32 = 4;
pub const INPUT_ENGLISH: u32 = 0;
pub const INPUT_RUSSIAN: u32 = 1;
pub const INPUT_MARK_SIZE: u32 = 8;
pub const INPUT_NAME_SIZE: u32 = 48;
pub const INPUT_REPEATS: u32 = 1;
pub const INPUT_COARSE: u32 = 2;
pub const INPUT_EV_KEY: u32 = 1;
pub const INPUT_EV_MOUSE: u32 = 2;
pub const INPUT_EV_JOYSTICK: u32 = 3;
pub const INPUT_EV_LANGUAGE: u32 = 4;
pub const INPUT_EV_ATTACHED: u32 = 5;
pub const INPUT_EV_DETACHED: u32 = 6;
pub const INPUT_EV_LOST: u32 = 7;
pub const INPUT_EV_BUTTON: u32 = 8;
pub const INPUT_EV_AXIS: u32 = 9;
pub const INPUT_EV_LIGHTS: u32 = 10;
pub const INPUT_KEY_CODE: u32 = 255;
pub const INPUT_PRESSED: u32 = 256;
pub const INPUT_REPEATED: u32 = 512;
pub const INPUT_SHIFT: u32 = 65536;
pub const INPUT_CTRL: u32 = 131072;
pub const INPUT_ALT: u32 = 262144;
pub const INPUT_GUI: u32 = 524288;
pub const INPUT_STICK_RIGHT: u32 = 1;
pub const INPUT_STICK_LEFT: u32 = 2;
pub const INPUT_STICK_DOWN: u32 = 4;
pub const INPUT_STICK_UP: u32 = 8;
pub const INPUT_STICK_FIRE: u32 = 16;
pub const INPUT_PAD_UP: u32 = 33;
pub const INPUT_PAD_RIGHT: u32 = 34;
pub const INPUT_PAD_DOWN: u32 = 35;
pub const INPUT_PAD_LEFT: u32 = 36;
pub const INPUT_AXIS_X: u32 = 64;
pub const INPUT_AXIS_Y: u32 = 65;
pub const INPUT_AXIS_Z: u32 = 66;
pub const INPUT_AXIS_RX: u32 = 67;
pub const INPUT_AXIS_RY: u32 = 68;
pub const INPUT_AXIS_RZ: u32 = 69;
pub const INPUT_AXIS_SLIDER: u32 = 70;
pub const INPUT_AXIS_DIAL: u32 = 71;
pub const INPUT_AXIS_RUDDER: u32 = 72;
pub const INPUT_AXIS_THROTTLE: u32 = 73;
pub const INPUT_AXIS_GAS: u32 = 74;
pub const INPUT_AXIS_BRAKE: u32 = 75;
pub const INPUT_LIGHT_NUM: u32 = 1;
pub const INPUT_LIGHT_CAPS: u32 = 2;
pub const INPUT_LIGHT_SCROLL: u32 = 4;
pub const INPUT_SIDE_WHEEL: u32 = 16;
pub const INPUT_KEY_A: u32 = 4;
pub const INPUT_KEY_1: u32 = 30;
pub const INPUT_KEY_0: u32 = 39;
pub const INPUT_KEY_ENTER: u32 = 40;
pub const INPUT_KEY_ESC: u32 = 41;
pub const INPUT_KEY_BACKSPACE: u32 = 42;
pub const INPUT_KEY_TAB: u32 = 43;
pub const INPUT_KEY_SPACE: u32 = 44;
pub const INPUT_KEY_CAPS: u32 = 57;
pub const INPUT_KEY_F1: u32 = 58;
pub const INPUT_KEY_F12: u32 = 69;
pub const INPUT_KEY_PRINT: u32 = 70;
pub const INPUT_KEY_SCROLL: u32 = 71;
pub const INPUT_KEY_PAUSE: u32 = 72;
pub const INPUT_KEY_INSERT: u32 = 73;
pub const INPUT_KEY_HOME: u32 = 74;
pub const INPUT_KEY_PAGE_UP: u32 = 75;
pub const INPUT_KEY_DELETE: u32 = 76;
pub const INPUT_KEY_END: u32 = 77;
pub const INPUT_KEY_PAGE_DOWN: u32 = 78;
pub const INPUT_KEY_RIGHT: u32 = 79;
pub const INPUT_KEY_LEFT: u32 = 80;
pub const INPUT_KEY_DOWN: u32 = 81;
pub const INPUT_KEY_UP: u32 = 82;
pub const INPUT_KEY_NUM_LOCK: u32 = 83;
pub const INPUT_KEY_PAD_SLASH: u32 = 84;
pub const INPUT_KEY_PAD_ENTER: u32 = 88;
pub const INPUT_KEY_PAD_1: u32 = 89;
pub const INPUT_KEY_PAD_DOT: u32 = 99;
pub const INPUT_KEY_MENU: u32 = 101;
pub const INPUT_KEY_LEFT_CTRL: u32 = 224;
pub const INPUT_KEY_LEFT_SHIFT: u32 = 225;
pub const INPUT_KEY_LEFT_ALT: u32 = 226;
pub const INPUT_KEY_LEFT_GUI: u32 = 227;
pub const INPUT_KEY_RIGHT_CTRL: u32 = 228;
pub const INPUT_KEY_RIGHT_SHIFT: u32 = 229;
pub const INPUT_KEY_RIGHT_ALT: u32 = 230;
pub const INPUT_KEY_RIGHT_GUI: u32 = 231;
pub const INPUT_KEY_MUTE: u32 = 127;
pub const INPUT_KEY_LOUDER: u32 = 128;
pub const INPUT_KEY_QUIETER: u32 = 129;
pub const INPUT_KEY_PLAY: u32 = 232;
pub const INPUT_KEY_STOP: u32 = 233;
pub const INPUT_KEY_PREVIOUS: u32 = 234;
pub const INPUT_KEY_NEXT: u32 = 235;
pub const INPUT_KEY_EJECT: u32 = 236;
pub const INPUT_KEY_BRIGHTER: u32 = 237;
pub const INPUT_KEY_DARKER: u32 = 238;
pub const INPUT_KEY_BACK: u32 = 239;
pub const INPUT_KEY_FORWARD: u32 = 240;
pub const INPUT_KEY_HOME_PAGE: u32 = 241;
pub const INPUT_KEY_SEARCH: u32 = 242;
pub const INPUT_KEY_MAIL: u32 = 243;
pub const INPUT_KEY_CALCULATOR: u32 = 244;
pub const INPUT_KEY_FILES: u32 = 245;
pub const INPUT_KEY_PLAYER: u32 = 246;
pub const INPUT_KEY_POWER: u32 = 247;
pub const INPUT_KEY_SLEEP: u32 = 248;
pub const INPUT_KEY_WAKE: u32 = 249;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct input_item {
    pub device: u32,
    pub kind: u8,
    pub code: u8,
    pub x: u16,
    pub y: u16,
    pub wheel: u16,
}
impl Default for input_item { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for input_item {}

// ---- clock.h ----
pub const CLOCK_EARLIEST: u32 = 1790812800;
pub const CLOCK_GET: u32 = 1;
pub const CLOCK_SET: u32 = 2;
pub const CLOCK_WATCH: u32 = 3;
pub const CLOCK_PLACE: u32 = 4;
pub const CLOCK_CHANGED: u32 = 1;
pub const CLOCK_TIME: u32 = 1;
pub const CLOCK_ZONE: u32 = 2;
pub const CLOCK_SUMMER: u32 = 3;
pub const CLOCK_LOCAL: u32 = 256;
pub const CLOCK_ASKED: u32 = 512;
pub const CLOCK_UNKNOWN: u32 = 0;
pub const CLOCK_FROM_EVO: u32 = 1;
pub const CLOCK_FROM_NETWORK: u32 = 2;
pub const CLOCK_FROM_USER: u32 = 3;

// ---- evo_sound.h ----
pub const SOUND_CARDS: u32 = 1;
pub const SOUND_OPEN: u32 = 2;
pub const SOUND_MEMORY: u32 = 3;
pub const SOUND_PUT: u32 = 4;
pub const SOUND_PLAY: u32 = 5;
pub const SOUND_PAUSE: u32 = 6;
pub const SOUND_CLOSE: u32 = 7;
pub const SOUND_STATE: u32 = 8;
pub const SOUND_GS_OPEN: u32 = 9;
pub const SOUND_GS_DATA: u32 = 10;
pub const SOUND_GS_START: u32 = 11;
pub const SOUND_IS_CLOSED: u32 = 0;
pub const SOUND_IS_PAUSED: u32 = 1;
pub const SOUND_IS_PLAYING: u32 = 2;
pub const SOUND_IS_FINISHED: u32 = 3;
pub const SOUND_IS_FAILED: u32 = 4;
pub const SOUND_AY0: u32 = 0;
pub const SOUND_AY1: u32 = 1;
pub const SOUND_FM0: u32 = 2;
pub const SOUND_FM1: u32 = 3;
pub const SOUND_SAA: u32 = 4;
pub const SOUND_OPL0: u32 = 5;
pub const SOUND_OPL1: u32 = 6;
pub const SOUND_WAVE: u32 = 7;
pub const SOUND_WAIT: u32 = 240;
pub const SOUND_END: u32 = 255;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct sound_item {
    pub chip: u8,
    pub reg: u8,
    pub value: u8,
    pub extra: u8,
}
impl Default for sound_item { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for sound_item {}

// ---- wc.h ----
pub const WC_RUN: u32 = 1;

// ---- evorun.h ----
pub const EVORUN_LOOK: u32 = 1;
pub const EVORUN_START: u32 = 2;
pub const EVORUN_STATE: u32 = 3;
pub const EVORUN_STOP: u32 = 4;
pub const EVORUN_SPG: u32 = 1;
pub const EVORUN_HOBETA: u32 = 2;
pub const EVORUN_TRD: u32 = 3;
pub const EVORUN_SCL: u32 = 4;
pub const EVORUN_E_KIND: u32 = 1;
pub const EVORUN_E_OLD_SPG: u32 = 2;
pub const EVORUN_E_NEW_SPG: u32 = 3;
pub const EVORUN_E_BROKEN: u32 = 4;
pub const EVORUN_E_TOO_LONG: u32 = 5;
pub const EVORUN_E_TOO_LOW: u32 = 6;
pub const EVORUN_E_NO_EVO: u32 = 7;
pub const EVORUN_E_OLD_AGENT: u32 = 8;
pub const EVORUN_E_ORDER: u32 = 9;
pub const EVORUN_E_FILE: u32 = 10;
pub const EVORUN_BOOT: u32 = 0;
pub const EVORUN_TRDOS: u32 = 1;
pub const EVORUN_BASIC: u32 = 2;
pub const EVORUN_3_5: u32 = 0;
pub const EVORUN_7: u32 = 1;
pub const EVORUN_14: u32 = 2;
pub const EVORUN_14_PLUS: u32 = 3;
pub const EVORUN_512K: u32 = 0;
pub const EVORUN_128K: u32 = 1;
pub const EVORUN_AUTO: u32 = 2;
pub const EVORUN_1024K: u32 = 3;
pub const EVORUN_USUAL: u32 = 16777216;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct evorun_about {
    pub mark: [u8; 32],
    pub kind: u32,
    pub problem: u32,
    pub clock: u32,
    pub saves: u32,
    pub title: [u8; 68],
}
impl Default for evorun_about { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for evorun_about {}

// ---- link.h ----
pub const LINK_INFO: u32 = 1;
pub const LINK_SEND: u32 = 2;
pub const LINK_TAKE: u32 = 3;
pub const LINK_WATCH: u32 = 4;
pub const LINK_CHANGED: u32 = 1;
pub const LINK_FRAMES: u32 = 2;
pub const LINK_ROOM: u32 = 3;
pub const LINK_UP: u32 = 1;
pub const LINK_FRAME: u32 = 1514;
pub const LINK_RECORD: u32 = 1516;
pub const LINK_BATCH: u32 = 16384;

// ---- radio.h ----
pub const RADIO_STATE: u32 = 1;
pub const RADIO_SCAN: u32 = 2;
pub const RADIO_FOUND: u32 = 3;
pub const RADIO_JOIN: u32 = 4;
pub const RADIO_LEAVE: u32 = 5;
pub const RADIO_WATCH: u32 = 6;
pub const RADIO_CHANGED: u32 = 1;
pub const RADIO_SCANNED: u32 = 2;
pub const RADIO_FREE: u32 = 0;
pub const RADIO_JOINING: u32 = 1;
pub const RADIO_JOINED: u32 = 2;
pub const RADIO_WHY_NONE: u32 = 0;
pub const RADIO_WHY_ASKED: u32 = 1;
pub const RADIO_WHY_ABSENT: u32 = 2;
pub const RADIO_WHY_PASSWORD: u32 = 3;
pub const RADIO_WHY_SECURITY: u32 = 4;
pub const RADIO_WHY_REFUSED: u32 = 5;
pub const RADIO_WHY_LOST: u32 = 6;
pub const RADIO_OPEN: u32 = 0;
pub const RADIO_WEP: u32 = 1;
pub const RADIO_WPA: u32 = 2;
pub const RADIO_WPA2: u32 = 3;
pub const RADIO_WPA3: u32 = 4;
pub const RADIO_COMPANY: u32 = 5;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct radio_network {
    pub name: [u8; 33],
    pub security: u8,
    pub channel: u8,
    pub signal: i8,
    pub mac: [u8; 6],
    pub standard: u8,
    pub spare: u8,
}
impl Default for radio_network { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for radio_network {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct radio_join {
    pub name: [u8; 33],
    pub password: [u8; 65],
    pub channel: u8,
    pub mac: [u8; 6],
    pub spare: [u8; 3],
}
impl Default for radio_join { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for radio_join {}

// ---- wifi.h ----
pub const WIFI_STATE: u32 = 1;
pub const WIFI_SCAN: u32 = 2;
pub const WIFI_JOIN: u32 = 3;
pub const WIFI_FORGET: u32 = 4;
pub const WIFI_KNOWN: u32 = 5;
pub const WIFI_SWITCH: u32 = 6;
pub const WIFI_WATCH: u32 = 7;
pub const WIFI_PASSWORD: u32 = 8;
pub const WIFI_CHANGED: u32 = 1;
pub const WIFI_OFF: u32 = 0;
pub const WIFI_ALONE: u32 = 1;
pub const WIFI_SEARCHING: u32 = 2;
pub const WIFI_JOINING: u32 = 3;
pub const WIFI_JOINED: u32 = 4;
pub const WIFI_WHY_NONE: u32 = 0;
pub const WIFI_WHY_ABSENT: u32 = 2;
pub const WIFI_WHY_PASSWORD: u32 = 3;
pub const WIFI_WHY_SECURITY: u32 = 4;
pub const WIFI_WHY_REFUSED: u32 = 5;
pub const WIFI_WHY_LOST: u32 = 6;
pub const WIFI_WHY_NO_ANSWER: u32 = 7;
pub const WIFI_KNOWN_NETWORK: u32 = 1;
pub const WIFI_CURRENT: u32 = 2;
pub const WIFI_NAME_SIZE: u32 = 33;
pub const WIFI_PASSWORD_SIZE: u32 = 65;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct wifi_network {
    pub name: [u8; 33],
    pub security: u8,
    pub channel: u8,
    pub signal: i8,
    pub flags: u8,
    pub standard: u8,
}
impl Default for wifi_network { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for wifi_network {}

// ---- hci.h ----
pub const HCI_INFO: u32 = 1;
pub const HCI_SEND: u32 = 2;
pub const HCI_TAKE: u32 = 3;
pub const HCI_WATCH: u32 = 4;
pub const HCI_CHANGED: u32 = 1;
pub const HCI_MESSAGES: u32 = 2;
pub const HCI_OFF: u32 = 0;
pub const HCI_STARTING: u32 = 1;
pub const HCI_READY: u32 = 2;
pub const HCI_BROKEN: u32 = 3;
pub const HCI_COMMAND: u32 = 1;
pub const HCI_DATA: u32 = 2;
pub const HCI_VOICE: u32 = 3;
pub const HCI_EVENT: u32 = 4;
pub const HCI_MESSAGE: u32 = 1100;
pub const HCI_RECORD: u32 = 1104;
pub const HCI_BATCH: u32 = 8192;

// ---- bluetooth.h ----
pub const BLUETOOTH_STATE: u32 = 1;
pub const BLUETOOTH_SWITCH: u32 = 2;
pub const BLUETOOTH_WATCH: u32 = 3;
pub const BLUETOOTH_DEVICES: u32 = 4;
pub const BLUETOOTH_SEARCH: u32 = 5;
pub const BLUETOOTH_PAIR: u32 = 6;
pub const BLUETOOTH_ANSWER: u32 = 7;
pub const BLUETOOTH_FORGET: u32 = 8;
pub const BLUETOOTH_CONNECT: u32 = 9;
pub const BLUETOOTH_VISIBLE: u32 = 10;
pub const BLUETOOTH_LISTEN: u32 = 16;
pub const BLUETOOTH_TAKE: u32 = 17;
pub const BLUETOOTH_OPEN: u32 = 24;
pub const BLUETOOTH_VALUES: u32 = 25;
pub const BLUETOOTH_READ: u32 = 26;
pub const BLUETOOTH_WRITE: u32 = 27;
pub const BLUETOOTH_FOLLOW: u32 = 28;
pub const BLUETOOTH_CLOSE: u32 = 29;
pub const BLUETOOTH_CHANGED: u32 = 1;
pub const BLUETOOTH_ASKS: u32 = 2;
pub const BLUETOOTH_PAIRED: u32 = 3;
pub const BLUETOOTH_HEARD: u32 = 4;
pub const BLUETOOTH_OFF: u32 = 0;
pub const BLUETOOTH_STARTING: u32 = 1;
pub const BLUETOOTH_READY: u32 = 2;
pub const BLUETOOTH_BROKEN: u32 = 3;
pub const BLUETOOTH_SEARCHING: u32 = 1;
pub const BLUETOOTH_PAIRING: u32 = 2;
pub const BLUETOOTH_SHOWN: u32 = 4;
pub const BLUETOOTH_NOTHING: u32 = 0;
pub const BLUETOOTH_SHOW: u32 = 1;
pub const BLUETOOTH_CONFIRM: u32 = 2;
pub const BLUETOOTH_ENTER: u32 = 3;
pub const BLUETOOTH_ALLOW: u32 = 4;
pub const BLUETOOTH_WHY_NONE: u32 = 0;
pub const BLUETOOTH_WHY_SILENT: u32 = 1;
pub const BLUETOOTH_WHY_REFUSED: u32 = 2;
pub const BLUETOOTH_WHY_CODE: u32 = 3;
pub const BLUETOOTH_WHY_PERSON: u32 = 4;
pub const BLUETOOTH_WHY_LOST: u32 = 5;
pub const BLUETOOTH_WHY_STRANGE: u32 = 6;
pub const BLUETOOTH_WHY_FULL: u32 = 7;
pub const BLUETOOTH_WHY_FORGOTTEN: u32 = 8;
pub const BLUETOOTH_WHY_OFF: u32 = 9;
pub const BLUETOOTH_CLASSIC: u32 = 0;
pub const BLUETOOTH_LE: u32 = 1;
pub const BLUETOOTH_LE_RANDOM: u32 = 2;
pub const BLUETOOTH_UNKNOWN: u32 = 0;
pub const BLUETOOTH_KEYBOARD: u32 = 1;
pub const BLUETOOTH_MOUSE: u32 = 2;
pub const BLUETOOTH_GAMEPAD: u32 = 3;
pub const BLUETOOTH_COMBO: u32 = 4;
pub const BLUETOOTH_SOUND: u32 = 5;
pub const BLUETOOTH_PHONE: u32 = 6;
pub const BLUETOOTH_COMPUTER: u32 = 7;
pub const BLUETOOTH_SENSOR: u32 = 8;
pub const BLUETOOTH_KNOWN: u32 = 1;
pub const BLUETOOTH_CONNECTED: u32 = 2;
pub const BLUETOOTH_CHECKED: u32 = 4;
pub const BLUETOOTH_PLAYS: u32 = 8;
pub const BLUETOOTH_SENDS: u32 = 16;
pub const BLUETOOTH_NAME_SIZE: u32 = 64;
pub const BLUETOOTH_BY_ALL: u32 = 0;
pub const BLUETOOTH_BY_ADDRESS: u32 = 1;
pub const BLUETOOTH_BY_NAME: u32 = 2;
pub const BLUETOOTH_BY_SERVICE: u32 = 3;
pub const BLUETOOTH_BY_COMPANY: u32 = 4;
pub const BLUETOOTH_CAN_READ: u32 = 2;
pub const BLUETOOTH_CAN_WRITE_FAST: u32 = 4;
pub const BLUETOOTH_CAN_WRITE: u32 = 8;
pub const BLUETOOTH_CAN_FOLLOW: u32 = 48;
pub const BLUETOOTH_VALUE_LIMIT: u32 = 512;
pub const BLUETOOTH_DATA_LIMIT: u32 = 1600;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct bluetooth_address {
    pub address: [u8; 6],
    pub r#type: u8,
}
impl Default for bluetooth_address { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for bluetooth_address {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct bluetooth_device {
    pub address: [u8; 6],
    pub r#type: u8,
    pub kind: u8,
    pub flags: u8,
    pub signal: i8,
    pub battery: u8,
    pub why: u8,
    pub name: [u8; 64],
}
impl Default for bluetooth_device { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for bluetooth_device {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct bluetooth_state {
    pub address: [u8; 6],
    pub question: u8,
    pub kind: u8,
    pub code: u32,
    pub device: [u8; 6],
    pub r#type: u8,
    pub reserved: u8,
}
impl Default for bluetooth_state { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for bluetooth_state {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct bluetooth_record {
    pub address: [u8; 6],
    pub r#type: u8,
    pub signal: i8,
    pub time: u32,
    pub value: u16,
    pub size: u16,
}
impl Default for bluetooth_record { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for bluetooth_record {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct bluetooth_value {
    pub uuid: [u8; 16],
    pub service: [u8; 16],
    pub number: u16,
    pub abilities: u16,
}
impl Default for bluetooth_value { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for bluetooth_value {}

// ---- net.h ----
pub const NET_OPEN: u32 = 1;
pub const NET_CLOSE: u32 = 2;
pub const NET_BIND: u32 = 3;
pub const NET_CONNECT: u32 = 4;
pub const NET_LISTEN: u32 = 5;
pub const NET_ACCEPT: u32 = 6;
pub const NET_SEND: u32 = 7;
pub const NET_RECEIVE: u32 = 8;
pub const NET_SEND_TO: u32 = 9;
pub const NET_RECEIVE_FROM: u32 = 10;
pub const NET_FINISH: u32 = 11;
pub const NET_ADDRESS: u32 = 12;
pub const NET_SET: u32 = 13;
pub const NET_READY: u32 = 14;
pub const NET_WATCH: u32 = 15;
pub const NET_FIND: u32 = 16;
pub const NET_INFO: u32 = 17;
pub const NET_CONNECT_TO: u32 = 18;
pub const NET_TCP: u32 = 1;
pub const NET_UDP: u32 = 2;
pub const NET_PEEK: u32 = 1;
pub const NET_CAN_RECEIVE: u32 = 1;
pub const NET_CAN_SEND: u32 = 2;
pub const NET_FAILED: u32 = 4;
pub const NET_KEEP_ALIVE: u32 = 1;
pub const NET_NO_DELAY: u32 = 2;
pub const NET_JOIN: u32 = 3;
pub const NET_SOCKET: u32 = 1;
pub const NET_CHANGED: u32 = 2;
pub const NET_E_REFUSED: u32 = 1;
pub const NET_E_RESET: u32 = 2;
pub const NET_E_LOST: u32 = 3;
pub const NET_E_NO_WAY: u32 = 4;
pub const NET_E_PORT_BUSY: u32 = 5;
pub const NET_E_NO_NAME: u32 = 6;
pub const NET_E_NO_DNS: u32 = 7;
pub const NET_E_NOT_CONNECTED: u32 = 8;
pub const NET_E_PROXY: u32 = 9;
pub const NET_ONLINE: u32 = 1;
pub const NET_LINK: u32 = 2;
pub const NET_MAIN: u32 = 4;
pub const NET_AUTOMATIC: u32 = 8;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct net_address {
    pub ip: [u8; 16],
    pub port: u16,
    pub family: u16,
}
impl Default for net_address { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for net_address {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct net_want {
    pub socket: u32,
    pub what: u32,
}
impl Default for net_want { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for net_want {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct net_info {
    pub link: [u8; 24],
    pub name: [u8; 33],
    pub mac: [u8; 6],
    pub spare: u8,
    pub flags: u32,
    pub address: [u8; 4],
    pub mask: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub dns_second: [u8; 4],
    pub received: u32,
    pub sent: u32,
    pub dropped: u32,
}
impl Default for net_info { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for net_info {}

// ---- tls.h ----
pub const TLS_INFO: u32 = 64;
pub const TLS_PRESENTED: u32 = 65;
pub const TLS_LIST: u32 = 66;
pub const TLS_LOOK: u32 = 67;
pub const TLS_TRUST: u32 = 68;
pub const TLS_DISTRUST: u32 = 69;
pub const TLS_RESTORE: u32 = 70;
pub const TLS_E_NO_TIME: u32 = 64;
pub const TLS_E_NOT_TRUSTED: u32 = 65;
pub const TLS_E_EXPIRED: u32 = 66;
pub const TLS_E_TOO_EARLY: u32 = 67;
pub const TLS_E_OTHER_NAME: u32 = 68;
pub const TLS_E_BAD_CERTIFICATE: u32 = 69;
pub const TLS_E_REFUSED: u32 = 70;
pub const TLS_E_NO_COMMON: u32 = 71;
pub const TLS_E_SPOILED: u32 = 72;
pub const TLS_E_CUT: u32 = 73;
pub const TLS_OWN: u32 = 1;
pub const TLS_OFF: u32 = 2;
pub const TLS_CENTER: u32 = 4;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct tls_info {
    pub version: u32,
    pub suite: u32,
    pub suite_name: [u8; 60],
    pub resumed: u32,
    pub took_ms: u32,
}
impl Default for tls_info { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for tls_info {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct tls_certificate {
    pub print: [u8; 32],
    pub flags: u32,
    pub from: u32,
    pub until: u32,
    pub name: [u8; 100],
    pub issuer: [u8; 100],
    pub host: [u8; 256],
}
impl Default for tls_certificate { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for tls_certificate {}

// ---- crypto.h ----
pub const CRYPTO_POWER_LIMIT: u32 = 512;
pub const CRYPTO_TAG: u32 = 16;
pub const CRYPTO_AAD_LIMIT: u32 = 64;
pub const CRYPTO_DATA_LIMIT: u32 = 16640;
pub const CRYPTO_POINT: u32 = 1;
pub const CRYPTO_SEAL: u32 = 2;
pub const CRYPTO_OPEN: u32 = 3;
pub const CRYPTO_INVERSE: u32 = 4;
pub const CRYPTO_POWER: u32 = 5;
pub const CRYPTO_SECRET: u32 = 0;
pub const CRYPTO_NOT_SECRET: u32 = 1;
pub const CRYPTO_BY_ORDER: u32 = 0;
pub const CRYPTO_BY_PRIME: u32 = 1;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct crypto_record {
    pub key: [u8; 32],
    pub nonce: [u8; 12],
    pub key_size: u8,
    pub aad_size: u8,
    pub reserved: [u8; 2],
}
impl Default for crypto_record { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for crypto_record {}

// ---- release.h ----
pub const OS_TITLE: &str = "OS31";
pub const OS_HOST: &str = "os31";
pub const OS_VERSION_SIZE: u32 = 24;
pub const OS_CHIP: &str = "esp32s31";
pub const OS_PACK_MAGIC: &str = "OSMODS2";
pub const OS_RELEASE_MAGIC: &str = "VDAC4OS";
pub const OS_FLASH_LAYOUT: u32 = 1;
pub const OS_RELEASE_FORMAT: u32 = 1;
pub const OS_RELEASE_PARTS: u32 = 6;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_pack {
    pub magic: [u8; 8],
    pub count: u32,
    pub size: u32,
    pub crc: u32,
    pub version: [u8; 24],
    pub build: u32,
}
impl Default for os_pack { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_pack {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_pack_entry {
    pub name: [u8; 24],
    pub offset: u32,
    pub size: u32,
    pub crc: u32,
}
impl Default for os_pack_entry { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_pack_entry {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_release_part {
    pub name: [u8; 16],
    pub size: u32,
    pub sha256: [u8; 32],
}
impl Default for os_release_part { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_release_part {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct os_release {
    pub magic: [u8; 8],
    pub format: u32,
    pub layout: u32,
    pub chip: [u8; 12],
    pub version: [u8; 24],
    pub build: u32,
    pub count: u32,
    pub part: [os_release_part; 6],
    pub spare: [u8; 136],
    pub crc: u32,
}
impl Default for os_release { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for os_release {}

// ---- slots.h ----
pub const SLOTS_INFO: u32 = 1;
pub const SLOTS_PREPARE: u32 = 2;
pub const SLOTS_WRITE: u32 = 3;
pub const SLOTS_READ: u32 = 4;
pub const SLOTS_SWITCH: u32 = 5;
pub const SLOTS_KEEP: u32 = 6;
pub const SLOTS_RESTART: u32 = 7;
pub const SLOTS_MODULES: u32 = 0;
pub const SLOTS_KERNEL: u32 = 1;
pub const SLOTS_EMPTY: u32 = 0;
pub const SLOTS_GOOD: u32 = 1;
pub const SLOTS_TRIAL: u32 = 2;
pub const SLOTS_REFUSED: u32 = 3;
pub const SLOTS_TRIAL_MS: u32 = 180000;
pub const SLOTS_RESET_POWER: u32 = 0;
pub const SLOTS_RESET_ASKED: u32 = 1;
pub const SLOTS_RESET_CRASH: u32 = 2;
pub const SLOTS_RESET_HANG: u32 = 3;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct slots_info {
    pub version: [u8; 24],
    pub build: u32,
    pub state: u32,
    pub room: [u32; 2],
    pub reset: u32,
}
impl Default for slots_info { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for slots_info {}

// ---- update.h ----
pub const UPDATE_STATE: u32 = 1;
pub const UPDATE_CHECK: u32 = 2;
pub const UPDATE_INSTALL: u32 = 3;
pub const UPDATE_BACK: u32 = 4;
pub const UPDATE_LAN: u32 = 5;
pub const UPDATE_LAN_SHOW: u32 = 0;
pub const UPDATE_LAN_ON: u32 = 1;
pub const UPDATE_LAN_OFF: u32 = 2;
pub const UPDATE_LAN_NEW: u32 = 3;
pub const UPDATE_PORT: u32 = 5077;
pub const UPDATE_IDLE: u32 = 0;
pub const UPDATE_ASKING: u32 = 1;
pub const UPDATE_LOADING: u32 = 2;
pub const UPDATE_CHECKING: u32 = 3;
pub const UPDATE_RESTARTING: u32 = 4;
pub const UPDATE_TRIAL: u32 = 5;
pub const UPDATE_NEVER: u32 = 0;
pub const UPDATE_KEPT: u32 = 1;
pub const UPDATE_RETURNED: u32 = 2;
pub const UPDATE_STOPPED: u32 = 3;
pub const UPDATE_E_SERVER: u32 = 128;
pub const UPDATE_E_NOTHING: u32 = 129;
pub const UPDATE_E_ANSWER: u32 = 130;
pub const UPDATE_E_NOT_RELEASE: u32 = 131;
pub const UPDATE_E_OTHER_CHIP: u32 = 132;
pub const UPDATE_E_OTHER_LAYOUT: u32 = 133;
pub const UPDATE_E_SHORT: u32 = 134;
pub const UPDATE_E_SPOILED: u32 = 135;
pub const UPDATE_E_FLASH: u32 = 136;
pub const UPDATE_E_FILE: u32 = 137;
pub const UPDATE_E_SOURCE: u32 = 138;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct update_state {
    pub phase: u32,
    pub done: u32,
    pub total: u32,
    pub status: i32,
    pub why: u32,
    pub more: u32,
    pub text: [u8; 120],
    pub version: [u8; 24],
    pub build: u32,
    pub other_build: u32,
    pub other_state: u32,
    pub other_version: [u8; 24],
    pub last: u32,
    pub last_build: u32,
    pub last_version: [u8; 24],
    pub last_text: [u8; 120],
}
impl Default for update_state { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for update_state {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct update_offer {
    pub version: [u8; 24],
    pub build: u32,
    pub size: u32,
    pub notes: [u8; 1000],
}
impl Default for update_offer { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for update_offer {}

// ---- led.h ----
pub const LED_SET: u32 = 1;

// ---- light.h ----
pub const LIGHT_RECEIVED: u32 = 1;
pub const LIGHT_SENT: u32 = 2;
pub const LIGHT_WRITTEN: u32 = 3;

// ---- serial.h ----
pub const SERIAL_READ: u32 = 1;
pub const SERIAL_WRITE: u32 = 2;
pub const SERIAL_BLOCK: u32 = 4096;
pub const SERIAL_NET_PORT: u32 = 5078;

// ---- journal.h ----
pub const JOURNAL_READ: u32 = 1;

// ---- share.h ----
pub const SHARE_STATE: u32 = 1;
pub const SHARE_GUEST: u32 = 2;
pub const SHARE_OFF: u32 = 0;
pub const SHARE_ON: u32 = 1;
pub const SHARE_WAITS: u32 = 2;

// ---- programs.h ----
pub const PROGRAMS_FILE_LIMIT: u32 = 0x800000;
pub const PROGRAMS_PATH_SIZE: u32 = 1024;
pub const PROGRAMS_LOOK: u32 = 1;
pub const PROGRAMS_ALLOW: u32 = 2;
pub const PROGRAMS_START: u32 = 3;
pub const PROGRAMS_LIST: u32 = 4;
pub const PROGRAMS_WAIT: u32 = 5;
pub const PROGRAMS_STOP: u32 = 6;
pub const PROGRAMS_ALLOWED: u32 = 7;
pub const PROGRAMS_FORGET: u32 = 8;
pub const PROGRAMS_CLEAN: u32 = 9;
pub const PROGRAMS_ABOUT: u32 = 10;
pub const PROGRAMS_NO_RIGHT: u32 = 0;
pub const PROGRAMS_ASKS: u32 = 1;
pub const PROGRAMS_NEVER: u32 = 2;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct programs_about {
    pub mark: [u8; 32],
    pub version: u32,
    pub size: u32,
    pub memory: u32,
    pub answer: u32,
    pub name: [u8; 24],
    pub rights: [u8; 256],
    pub about: [u8; 128],
    pub theme: [u8; 16],
}
impl Default for programs_about { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for programs_about {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct programs_running {
    pub number: u32,
    pub version: u32,
    pub kbytes: u32,
    pub threads: u32,
    pub seconds: u32,
    pub cached: u32,
    pub name: [u8; 24],
    pub app: [u8; 1024],
}
impl Default for programs_running { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for programs_running {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct programs_consent {
    pub mark: [u8; 32],
    pub name: [u8; 24],
    pub rights: [u8; 256],
}
impl Default for programs_consent { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for programs_consent {}

// ---- pcm.h ----
pub const PCM_INFO: u32 = 1;
pub const PCM_START: u32 = 2;
pub const PCM_WRITE: u32 = 3;
pub const PCM_STOP: u32 = 4;
pub const PCM_RATE_32000: u32 = 1;
pub const PCM_RATE_44100: u32 = 2;
pub const PCM_RATE_48000: u32 = 4;
pub const PCM_RATE_88200: u32 = 8;
pub const PCM_RATE_96000: u32 = 16;
pub const PCM_RATE_176400: u32 = 32;
pub const PCM_RATE_192000: u32 = 64;
pub const PCM_WRITE_LIMIT: u32 = 16384;

// ---- audio.h ----
pub const AUDIO_OPEN: u32 = 1;
pub const AUDIO_WRITE: u32 = 2;
pub const AUDIO_PAUSE: u32 = 3;
pub const AUDIO_FLUSH: u32 = 4;
pub const AUDIO_DRAIN: u32 = 5;
pub const AUDIO_STATE: u32 = 6;
pub const AUDIO_LEVEL: u32 = 7;
pub const AUDIO_CLOSE: u32 = 8;
pub const AUDIO_S16: u32 = 1;
pub const AUDIO_S32: u32 = 2;
pub const AUDIO_F32: u32 = 3;
pub const AUDIO_MONO: u32 = 256;
pub const AUDIO_LIVE: u32 = 512;
pub const AUDIO_NOW: u32 = 1;
pub const AUDIO_EV_MOVED: u32 = 1;
pub const AUDIO_OUTPUTS: u32 = 16;
pub const AUDIO_CHOOSE: u32 = 17;
pub const AUDIO_VOLUME: u32 = 18;
pub const AUDIO_STREAMS: u32 = 19;
pub const AUDIO_PROGRAM: u32 = 20;
pub const AUDIO_WATCH: u32 = 21;
pub const AUDIO_EV_CHANGED: u32 = 2;
pub const AUDIO_SAME: u32 = 4294967295;
pub const AUDIO_TITLE_SIZE: u32 = 48;
pub const AUDIO_DAC: u32 = 1;
pub const AUDIO_HEADPHONES: u32 = 2;
pub const AUDIO_SPEAKER: u32 = 3;
pub const AUDIO_CURRENT: u32 = 1;
pub const AUDIO_CHOSEN: u32 = 2;
pub const AUDIO_MUTED: u32 = 4;
pub const AUDIO_WAITS: u32 = 0;
pub const AUDIO_PLAYS: u32 = 1;
pub const AUDIO_PAUSED: u32 = 2;
pub const AUDIO_ATTACH: u32 = 32;
pub const AUDIO_DETACH: u32 = 33;
pub const AUDIO_PULL: u32 = 34;
pub const AUDIO_TURNED: u32 = 35;
pub const AUDIO_OWN_VOLUME: u32 = 1;
pub const AUDIO_EV_START: u32 = 3;
pub const AUDIO_EV_STOP: u32 = 4;
pub const AUDIO_EV_VOLUME: u32 = 5;
pub const AUDIO_WRITE_LIMIT: u32 = 65536;
pub const AUDIO_PULL_LIMIT: u32 = 16384;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct audio_output {
    pub number: u32,
    pub kind: u8,
    pub flags: u8,
    pub volume: u8,
    pub reserved: u8,
    pub rate: u32,
    pub missed: u32,
    pub name: [u8; 48],
}
impl Default for audio_output { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for audio_output {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct audio_stream {
    pub number: u32,
    pub process: u32,
    pub rate: u32,
    pub missed: u32,
    pub format: u16,
    pub state: u8,
    pub level: u8,
    pub program: u8,
    pub reserved: [u8; 3],
    pub from: [u8; 24],
    pub title: [u8; 48],
}
impl Default for audio_stream { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for audio_stream {}

// ---- tang.h ----
pub const TANG_POWERED: u32 = 1;
pub const TANG_CLOCK: u32 = 2;
pub const TANG_READ: u32 = 3;
pub const TANG_WRITE: u32 = 4;
pub const TANG_READ_WORDS: u32 = 144;
pub const TANG_WRITE_WORDS: u32 = 2048;
pub const TANG_ID: u32 = 0;
pub const TANG_VERSION: u32 = 4;
pub const TANG_SCRATCH: u32 = 60;
pub const TANG_ID_VALUE: u32 = 1447314228;
pub const TANG_CORE_TS: u32 = 1;
pub const TANG_CORE_OS: u32 = 16;

// ---- screen.h ----
pub const SCREEN_STATE: u32 = 1;
pub const SCREEN_WATCH: u32 = 2;
pub const SCREEN_FONT: u32 = 3;
pub const SCREEN_OPEN: u32 = 4;
pub const SCREEN_CLOSE: u32 = 5;
pub const SCREEN_DRAW: u32 = 6;
pub const SCREEN_POINTER: u32 = 7;
pub const SCREEN_RAISE: u32 = 8;
pub const SCREEN_LOOK: u32 = 19;
pub const SCREEN_ROOM: u32 = 9;
pub const SCREEN_SHELL: u32 = 10;
pub const SCREEN_SHEET: u32 = 11;
pub const SCREEN_SHOW: u32 = 12;
pub const SCREEN_PLACE: u32 = 13;
pub const SCREEN_KEYS: u32 = 14;
pub const SCREEN_LIST: u32 = 15;
pub const SCREEN_HIDE: u32 = 16;
pub const SCREEN_SHUT: u32 = 17;
pub const SCREEN_EDGES: u32 = 18;
pub const SCREEN_SEARCHING: u32 = 0;
pub const SCREEN_READY: u32 = 1;
pub const SCREEN_ABSENT: u32 = 2;
pub const SCREEN_STEPS: u32 = 65536;
pub const SCREEN_WINDOWS: u32 = 8;
pub const SCREEN_SHEETS: u32 = 64;
pub const SCREEN_TITLE_SIZE: u32 = 64;
pub const SCREEN_FRAME_WIDTH: u32 = 16;
pub const SCREEN_FRAME_HEIGHT: u32 = 40;
pub const SCREEN_PICTURE: u32 = 1;
pub const SCREEN_SPARE: u32 = 2;
pub const SCREEN_FULL: u32 = 1;
pub const SCREEN_MENUS: u32 = 2;
pub const SCREEN_FLOOR_FULL: u32 = 1000;
pub const SCREEN_FLOOR_MENU: u32 = 2000;
pub const SCREEN_FLOOR_ASK: u32 = 3000;
pub const SCREEN_FRONT: u32 = 1;
pub const SCREEN_HIDDEN: u32 = 2;
pub const SCREEN_DOUBLE: u32 = 32768;
pub const SCREEN_ARROW: u32 = 0;
pub const SCREEN_HAND: u32 = 1;
pub const SCREEN_BUSY: u32 = 2;
pub const SCREEN_MONO: u32 = 0;
pub const SCREEN_SANS: u32 = 1;
pub const SCREEN_SANS_SMALL: u32 = 2;
pub const SCREEN_SANS_BODY: u32 = 3;
pub const SCREEN_SANS_TITLE: u32 = 4;
pub const SCREEN_CHANGED: u32 = 1;
pub const SCREEN_EV_MOUSE: u32 = 2;
pub const SCREEN_EV_LEFT: u32 = 3;
pub const SCREEN_EV_KEY: u32 = 4;
pub const SCREEN_EV_FOCUS: u32 = 5;
pub const SCREEN_EV_CLOSE: u32 = 6;
pub const SCREEN_EV_START: u32 = 7;
pub const SCREEN_EV_MENU: u32 = 8;
pub const SCREEN_EV_WINDOWS: u32 = 9;
pub const SCREEN_EV_ITEMS: u32 = 10;
pub const SCREEN_FILL: u32 = 1;
pub const SCREEN_TEXT: u32 = 2;
pub const SCREEN_BOX: u32 = 3;
pub const SCREEN_PATH: u32 = 4;
pub const SCREEN_PIXELS: u32 = 5;
pub const SCREEN_MOVE: u32 = 0;
pub const SCREEN_LINE: u32 = 1;
pub const SCREEN_CURVE: u32 = 2;
pub const SCREEN_BEZIER: u32 = 3;
pub const SCREEN_PATH_NUMBERS: u32 = 4096;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct screen_fill {
    pub size: u16,
    pub kind: u16,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub color: u32,
}
impl Default for screen_fill { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for screen_fill {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct screen_text {
    pub size: u16,
    pub kind: u16,
    pub x: i16,
    pub y: i16,
    pub font: u16,
    pub bytes: u16,
    pub color: u32,
}
impl Default for screen_text { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for screen_text {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct screen_box {
    pub size: u16,
    pub kind: u16,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub color: u32,
    pub radius: u16,
    pub line: u16,
    pub blur: u16,
    pub zero: u16,
}
impl Default for screen_box { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for screen_box {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct screen_path {
    pub size: u16,
    pub kind: u16,
    pub x: i16,
    pub y: i16,
    pub count: u16,
    pub holes: u16,
    pub color: u32,
}
impl Default for screen_path { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for screen_path {}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct screen_pixels {
    pub size: u16,
    pub kind: u16,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
}
impl Default for screen_pixels { fn default() -> Self { unsafe { core::mem::zeroed() } } }
unsafe impl crate::Plain for screen_pixels {}

// ---- app.h ----
pub const APP_OPEN: u32 = 1;

// ---- shell.h ----
pub const SHELL_OPEN: u32 = 1;
pub const SHELL_MENU: u32 = 2;
pub const SHELL_ADD: u32 = 3;
pub const SHELL_EV_CHOICE: u32 = 1;

// ---- picture.h ----
pub const PICTURE_OPEN: u32 = 1;
pub const PICTURE_READ: u32 = 2;
pub const PICTURE_CLOSE: u32 = 3;
pub const PICTURE_INSIDE: u32 = 0;
pub const PICTURE_COVER: u32 = 1;
pub const PICTURE_LIMIT: u32 = 8;

// ---- lastlog.h ----
pub const LASTLOG_PATH: &str = "/sys/journal%u.txt";
pub const LASTLOG_SAVE: u32 = 1;
pub const LASTLOG_FORGET: u32 = 2;
pub const LASTLOG_COUNT: u32 = 8;

// ---- nettime.h ----
pub const NETTIME_STATE: u32 = 1;
pub const NETTIME_SYNC: u32 = 2;
pub const NETTIME_WATCH: u32 = 3;
pub const NETTIME_CHANGED: u32 = 1;
pub const NETTIME_OFF: u32 = 0;
pub const NETTIME_WAITING: u32 = 1;
pub const NETTIME_GOOD: u32 = 2;
pub const NETTIME_SILENT: u32 = 3;

pub(crate) const ERRORS: &[(i32, &str)] = &[
    (OS_E_BAD_CALL, "OS_E_BAD_CALL"),
    (OS_E_BAD_ADDRESS, "OS_E_BAD_ADDRESS"),
    (OS_E_BAD_VALUE, "OS_E_BAD_VALUE"),
    (OS_E_NO_MEMORY, "OS_E_NO_MEMORY"),
    (OS_E_BAD_HANDLE, "OS_E_BAD_HANDLE"),
    (OS_E_ABSENT, "OS_E_ABSENT"),
    (OS_E_DENIED, "OS_E_DENIED"),
    (OS_E_TIMEOUT, "OS_E_TIMEOUT"),
    (OS_E_RESTARTED, "OS_E_RESTARTED"),
    (OS_E_STOPPED, "OS_E_STOPPED"),
    (OS_E_TOO_BIG, "OS_E_TOO_BIG"),
    (OS_E_FULL, "OS_E_FULL"),
    (OS_E_NOT_FOUND, "OS_E_NOT_FOUND"),
    (OS_E_EXISTS, "OS_E_EXISTS"),
    (OS_E_IO, "OS_E_IO"),
    (OS_E_NO_SPACE, "OS_E_NO_SPACE"),
    (OS_E_NO_OPERATION, "OS_E_NO_OPERATION"),
    (OS_E_BAD_MODULE, "OS_E_BAD_MODULE"),
    (OS_E_CHANGED, "OS_E_CHANGED"),
    (OS_E_NO_MEDIA, "OS_E_NO_MEDIA"),
    (OS_E_READ_ONLY, "OS_E_READ_ONLY"),
    (OS_E_BUSY, "OS_E_BUSY"),
    (OS_E_NEWER, "OS_E_NEWER"),
];

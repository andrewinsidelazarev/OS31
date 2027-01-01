//! Служба console: команды человека — по кабелю USB, по домашней сети и в окне на экране. Всё, что она умеет, делают другие службы; здесь —
//! только разбор команды и понятный ответ.
//!
//! | файл | что в нём |
//! |---|---|
//! | `line` | линии, набор строки, история |
//! | `help` | справка, F1, Tab, опечатки |
//! | `common` | ошибки словами, даты, разбор строки |
//! | остальные | по одному делу: `wifi`, `network`, `time`, `applications`… |
//!
//! Команда — функция: консоль и то, что набрано после слова. Вернула ошибку — консоль назовёт её словами.
#![no_std]

#[path = "../../common/account.rs"]
mod account;
mod applications;
mod bluetooth;
mod certificates;
mod checkdisk;
mod common;
mod disks;
mod get;
mod guard;
mod help;
mod line;
mod network;
mod shares;
mod sound;
mod system;
mod time;
mod updates;
mod wifi;
mod xmem;

use line::Console;
use os::{Result, abi::OS_TITLE};

os::program!(main);

type Action = fn(&mut Console, &str) -> Result;

/// Строка справки. С `action` — сама команда, и в общем списке видна она. Без него — что команда умеет ещё: это покажет «help СЛОВО».
/// Слова из больших букв человек заменяет своими.
struct Command {
    name: &'static str,
    action: Option<Action>,
    about: &'static str,
}
const fn does(name: &'static str, action: Action, about: &'static str) -> Command {
    Command { name, action: Some(action), about }
}
const fn more(name: &'static str, about: &'static str) -> Command {
    Command { name, action: None, about }
}
/// Другое имя: в справке его нет.
const fn also(name: &'static str, action: Action) -> Command {
    Command { name, action: Some(action), about: "" }
}

static COMMANDS: [Command; 121] = [
    does("run PATH", applications::run, "start an application or an Evo program: SPG, $C, TRD, SCL"),
    more("run /evo/GAMES/Hello.app", "for example"),
    more("run /evo/GAMES/game.trd", "for example; the Evo goes to the game, and its RESET brings the OS back"),
    more("run game.trd trdos 7 512", "for example; boot, trdos, basic; 3.5, 7, 14, 14+ MHz; 128, 512, 1024 KB; cache"),
    does("programs", applications::programs, "applications that are running; is one genuine: verify PATH"),
    does("stop NUMBER", applications::stop, "stop an application; the numbers are in: programs"),
    also("verify PATH", applications::verify),
    does("rights", applications::rights, "what you have allowed to applications"),
    more("rights forget NAME", "ask you again"),
    does("files PATH", disks::files, "list files or disks. See also get, checkdisk and format"),
    more("files /evo", "for example: the card of the Evo"),
    also("get LINK FOLDER", get::get),
    also("checkdisk DISK", checkdisk::checkdisk),
    more("checkdisk /evo", "check FAT32 or exFAT without writing. Esc stops the check"),
    more("checkdisk /evo --full", "also read every sector"),
    more("checkdisk /evo --repair", "ask before fixing disk metadata. Can be combined with --full"),
    also("smart DISK", checkdisk::smart),
    more("smart /evo-nemo1", "read ATA S.M.A.R.T. status and attributes without changing settings"),
    also("surface DISK [--quick]", checkdisk::surface),
    more("surface /evo-nemo1", "read the entire physical disk, including all partitions. Esc stops the test"),
    more("surface /evo-nemo1 --quick", "sample up to 512 blocks of 32 KiB across the disk, including both ends"),
    also("format DISK", checkdisk::format),
    more("format DISK fat32 [LABEL]", "quick format erases all files on the volume. Type its full path to confirm"),
    more("format DISK exfat [LABEL]", "use quotes for spaces in a label. No boot or system disks"),
    does("link PATH TARGET", disks::link, "create a link to a file or a folder; remove it: unlink PATH"),
    also("unlink PATH", disks::unlink),
    does("wifi", wifi::wifi, "Wi-Fi: is it connected, and to what"),
    more("wifi join", "choose a network, type its password; it is remembered"),
    more("wifi scan", "networks in range"),
    more("wifi forget NAME", "forget a network"),
    more("wifi off", "turn the radio off"),
    more("wifi on", "turn the radio on"),
    does("bluetooth", bluetooth::bluetooth, "paired mice, keyboards, headphones"),
    more("bluetooth pair", "find a device and pair it"),
    more("bluetooth scan", "devices in range"),
    more("bluetooth connect NUMBER", "connect headphones or a phone now"),
    more("bluetooth disconnect NUMBER", "release them"),
    more("bluetooth visible", "let a phone or a computer find this board and pair with it"),
    more("bluetooth forget NUMBER", "forget a paired device"),
    more("bluetooth off", "turn the radio off"),
    more("bluetooth on", "turn the radio on"),
    does("sound", sound::sound, "where the sound goes, how loud it is and who plays"),
    more("sound volume 70", "how loud, 0…100"),
    more("sound volume PROGRAM 70", "the same for one program"),
    more("sound mute", "silence"),
    more("sound unmute", "sound again"),
    more("sound use NUMBER", "choose the output"),
    more("sound use auto", "the output connected last"),
    more("sound test", "a beep on the left, then on the right"),
    does("net", network::net, "addresses of this board in the network; also: arp, hostname"),
    more("net access", "who is in the network now and how far each program may go"),
    more("net access NAME home", "only the home network; also: internet, none"),
    does("find NAME", network::find, "the address of a server"),
    more("find example.org", "for example"),
    does("ping NAME", network::ping, "does a server or an address answer, and how fast"),
    more("ping 192.168.1.1", "for example: the router"),
    does("tls SERVER", certificates::tls, "is the secure connection to a server all right"),
    does("trust", certificates::trust, "certificates you have added or removed"),
    more("trust all", "every trusted certificate"),
    more("trust show NUMBER", "details"),
    more("trust add SERVER", "trust the certificate this server shows"),
    more("trust add FILE", "trust a certificate from a PEM or DER file; without a name, paste its text"),
    more("trust remove NUMBER", "stop trusting"),
    more("trust return NUMBER", "bring a built-in one back"),
    does("update", updates::update, "version of the OS and the last update"),
    more("update check", "is there a new version"),
    more("update install", "install it"),
    more("update install FILE", "install a version from a file"),
    more("update back", "return to the previous version"),
    more("update core", "write the OS core that came with this OS to Tang"),
    more("update lan on", "let computers of the home network in: updates, console, keyboard, mouse"),
    more("update lan off", "let nobody in"),
    more("update lan new", "another code for those computers"),
    does("share", shares::share, "files of this board on your computers"),
    more("share on", "open them as Windows folders and by FTP"),
    more("share on smb", "only as Windows folders"),
    more("share on ftp", "only by FTP"),
    more("share new", "open them with a new name and password"),
    more("share off", "close them; the name and password are kept"),
    more("share off smb", "only one of them: smb or ftp"),
    more("share forget", "close them and erase the name and password"),
    does("time", time::time, "date and time"),
    more("time sync", "check the clock with the internet now"),
    more("time internet off", "do not take the time from the internet; time internet on brings it back"),
    more("time zone", "cities to choose from"),
    more("time zone Rome", "the time of this city; summer time comes by itself"),
    does("settings", system::settings, "everything that can be set, and how it is set"),
    more("settings net.", "only what starts with net."),
    does("set KEY VALUE", system::set, "change a setting"),
    more("set screen.size 95", "the monitor cuts the edges: 95 or 90; the whole picture: 100"),
    more("set screen.hz 50", "50 or 60 frames a second"),
    more("set net.name NAME", "name of this board in the network"),
    more("set KEY", "forget a setting, it is as in a new OS: unset KEY"),
    also("unset KEY", system::unset),
    does("modules", system::modules, "what the OS is made of"),
    more("modules load", "how busy the processor is and with what; modules load 10: watch it for 10 seconds"),
    does("journal", disks::journal, "what the OS wrote down at each start"),
    more("journal NUMBER", "read one of them"),
    more("journal save", "write it down now"),
    more("journal forget", "erase all of them"),
    does("memory", system::memory, "free memory"),
    does("xmem", xmem::xmem, "Evo memory pool, per-process quota and page map"),
    more("xmem test", "check two Evo pages and time a full write and read"),
    does("reboot", system::reboot, "restart the OS"),
    also("help", help::help),
    also("?", help::help), // так спрашивают те, кто пришёл из других систем
    also("dir", disks::files),
    also("ls", disks::files),
    // Имена, к которым привыкли в Windows и Linux: человеку не нужно угадывать, как это названо здесь.
    also("restart", system::reboot),
    also("arp", network::arp),
    also("hostname", network::hostname),
    also("ipconfig", network::net),
    also("ifconfig", network::net),
    also("ip", network::net),
    also("nslookup NAME", network::find),
    also("host NAME", network::find),
    also("free", system::memory),
    also("load", system::load),
    also("top", system::load),
    also("exit", system::no_exit),
    also("quit", system::no_exit),
];

fn run(c: &mut Console, line: &str) {
    let line = line.trim_matches(' ');
    if line.is_empty() {
        return;
    }
    get::tidy();
    let rest = line.split_once(' ').map_or("", |(_, rest)| rest.trim_start());
    match COMMANDS.iter().find(|command| command.action.is_some() && help::same(command.name, line)) {
        Some(Command { action: Some(action), .. }) => {
            if let Err(why) = action(c, rest) {
                c.complain(why);
            }
        }
        _ => help::unknown(c, line),
    }
}

fn main() -> Result {
    let mut c = Console::open()?;
    say!(c, "\n{OS_TITLE} console. All commands: help\n");
    loop {
        if let Some(line) = c.command("os31> ") {
            run(&mut c, &line);
        }
    }
}

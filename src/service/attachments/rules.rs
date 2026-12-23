//! What an attached file is refused for, or only marked with: the words for it, what of it an instance
//! decides, and what a name says by itself. The bytes are read by `kinds`, `archives`, `compound` and `pdf`.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

/// Something about a file that who opens it should know. Its code is part of the API: do not rename.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Concern {
    // What is refused, unless the instance allows it.
    /// The antivirus knows it. The only one that nobody can allow.
    Infected,
    Program,
    Installer,
    DiskImage,
    Shortcut,
    Macros,
    Disguised,
    DoubleExtension,
    Launch,
    Encrypted,
    Damaged,
    TooComplex,
    UnknownArchive,
    // What is only marked, unless the instance refuses it.
    PdfScripts,
    PdfPassword,
    Embedded,
    OldOffice,
    Scripts,
    /// HTML and SVG: a browser opens them from a disk, and runs what is in them.
    WebPage,
    UnknownType,
}

use Concern::*;

impl Concern {
    pub const ALL: [Self; 20] = [
        Infected,
        Program,
        Installer,
        DiskImage,
        Shortcut,
        Macros,
        Disguised,
        DoubleExtension,
        Launch,
        Encrypted,
        Damaged,
        TooComplex,
        UnknownArchive,
        PdfScripts,
        PdfPassword,
        Embedded,
        OldOffice,
        Scripts,
        WebPage,
        UnknownType,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Infected => "infected",
            Program => "program",
            Installer => "installer",
            DiskImage => "disk_image",
            Shortcut => "shortcut",
            Macros => "macros",
            Disguised => "disguised",
            DoubleExtension => "double_extension",
            Launch => "pdf_launch",
            Encrypted => "encrypted",
            Damaged => "damaged",
            TooComplex => "too_complex",
            UnknownArchive => "unknown_archive",
            PdfScripts => "pdf_scripts",
            PdfPassword => "pdf_password",
            Embedded => "embedded",
            OldOffice => "old_office",
            Scripts => "scripts",
            WebPage => "web_page",
            UnknownType => "unknown_type",
        }
    }

    pub fn of_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|concern| concern.code() == code)
    }

    /// Whether a file with it is refused where the instance says nothing.
    pub fn is_refused(self) -> bool {
        !matches!(
            self,
            PdfScripts | PdfPassword | Embedded | OldOffice | Scripts | WebPage | UnknownType
        )
    }

    /// What is wrong, after "this file".
    fn problem(self) -> &'static str {
        match self {
            Infected => "was found to be malware by the server's antivirus",
            Program => "is or holds a program",
            Installer => "is or holds an installer or a package of programs",
            DiskImage => "is or holds a disk image",
            Shortcut => "is or holds a shortcut, or another file that acts when it is opened",
            Macros => "is or holds an Office file with macros",
            Disguised => "is not what its name says",
            DoubleExtension => "has a name that hides its real extension",
            Launch => "is or holds a PDF that starts programs",
            Encrypted => "has a password, so it cannot be checked",
            Damaged => "is damaged or cut short, so it cannot be checked",
            TooComplex => {
                "holds too much to be checked: at most 10,000 files, 256 MB unpacked (and 200 times its \
                 size), and 3 archives inside one another"
            }
            UnknownArchive => "is or holds an archive of a format that cannot be checked",
            PdfScripts => "is or holds a PDF with scripts",
            PdfPassword => "is or holds a PDF with a password",
            Embedded => "has other files embedded in it",
            OldOffice => "is or holds an Office file of the format from before 2007",
            Scripts => "holds scripts that a double click would run",
            WebPage => "opens in the browser, where it can run scripts",
            UnknownType => "is of a type that nobody here recognises",
        }
    }

    /// What to do instead, a sentence.
    pub fn advice(self) -> &'static str {
        match self {
            Infected => "Do not send it again, and tell the person you work for",
            Program | Installer | DiskImage => {
                "Attach its source, its log or a link to where it is published instead"
            }
            Shortcut => "Write the address or the command in the text instead",
            Macros => "Save it without macros (.docx, .xlsx, .pptx) or as a PDF, and attach that",
            Disguised => "Give it the extension of what it is, or convert it to what its name says",
            DoubleExtension => "Rename it so that it has only its real extension",
            Launch => "Print or export it to a new PDF, and attach that",
            Encrypted => "Attach it without the password",
            Damaged => "Make it again, check that it opens, and attach that",
            TooComplex => "Attach only the files that matter, or several smaller archives",
            UnknownArchive => "Pack it again as .zip or .tar.gz, without a password",
            PdfScripts | PdfPassword => "Print or export it to a new PDF, and attach that",
            Embedded => "Attach the files by themselves",
            OldOffice => {
                "Save it in a newer format (.docx, .xlsx, .pptx) or as a PDF, and attach that"
            }
            Scripts => "Attach the scripts by themselves, as text",
            WebPage => "Attach a picture of it, or its text",
            UnknownType => "Attach it in a common format",
        }
    }
}

/// A concern, and the file inside of an archive that it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub concern: Concern,
    pub at: Option<String>,
    /// A command that makes a file which would be taken.
    pub instead: Option<&'static str>,
}

impl Finding {
    pub fn new(concern: Concern) -> Self {
        Self {
            concern,
            at: None,
            instead: None,
        }
    }
}

/// Why a file is not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Found(Finding),
    /// The instance does not take this group of types.
    Group(Group),
}

impl std::error::Error for Refusal {}

impl Refusal {
    /// A stable name, for programs and for the counts.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Found(finding) => finding.concern.code(),
            Self::Group(_) => "type_not_allowed",
        }
    }

    pub fn advice(&self) -> &'static str {
        match self {
            Self::Found(finding) => finding.concern.advice(),
            Self::Group(_) => "Put what matters of it in the text, or attach it in another format",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Found(Finding { concern, at, .. }) => {
                write!(f, "file: refused, since it {}", concern.problem())?;
                if let Some(at) = at {
                    write!(f, " ({at})")?;
                }
            }
            Self::Group(group) => write!(
                f,
                "file: refused, since this server takes no files of the kind `{}`",
                group.code()
            )?,
        }
        write!(f, ". {}", self.advice())?;
        match self {
            Self::Found(Finding {
                instead: Some(command),
                ..
            }) => write!(f, ": `{command}`"),
            _ => Ok(()),
        }
    }
}

/// Types that an instance can refuse together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Pdf,
    Office,
    Archive,
    Video,
    Audio,
}

impl Group {
    pub const ALL: [Self; 5] = [
        Self::Pdf,
        Self::Office,
        Self::Archive,
        Self::Video,
        Self::Audio,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Office => "office",
            Self::Archive => "archive",
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }

    /// Of a type that `kinds` gives.
    pub fn of(kind: &str) -> Option<Self> {
        match kind {
            "application/pdf" => Some(Self::Pdf),
            "application/zip" | "application/gzip" | "application/x-tar" => Some(Self::Archive),
            "application/rtf" | "application/msword" => Some(Self::Office),
            _ if kind.starts_with("video/") => Some(Self::Video),
            _ if kind.starts_with("audio/") => Some(Self::Audio),
            _ if kind.starts_with("application/vnd.openxmlformats")
                || kind.starts_with("application/vnd.oasis")
                || kind.starts_with("application/vnd.ms-") =>
            {
                Some(Self::Office)
            }
            _ => None,
        }
    }
}

/// What an instance decided: `FEEDME_FILES_ALLOW` and `FEEDME_FILES_REFUSE`.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// Refused by default, and here only marked.
    pub allow: BTreeSet<Concern>,
    /// Marked by default, and here refused.
    pub refuse: BTreeSet<Concern>,
    pub refuse_groups: BTreeSet<Group>,
}

/// One word of `FEEDME_FILES_REFUSE`.
#[derive(Debug, Clone, Copy)]
pub enum Refuse {
    Concern(Concern),
    Group(Group),
}

fn choices(codes: impl Iterator<Item = &'static str>) -> String {
    let codes: Vec<&str> = codes.collect();
    format!("use one of: {}", codes.join(", "))
}

/// A word of `FEEDME_FILES_ALLOW`.
pub fn parse_allow(word: &str) -> Result<Concern, String> {
    let can = |concern: &Concern| concern.is_refused() && *concern != Infected;
    Concern::of_code(word)
        .filter(can)
        .ok_or_else(|| choices(Concern::ALL.into_iter().filter(can).map(Concern::code)))
}

impl FromStr for Refuse {
    type Err = String;

    fn from_str(word: &str) -> Result<Self, String> {
        let marked = || Concern::ALL.into_iter().filter(|c| !c.is_refused());
        let group = Group::ALL.into_iter().find(|group| group.code() == word);
        let concern = marked().find(|concern| concern.code() == word);
        group
            .map(Self::Group)
            .or(concern.map(Self::Concern))
            .ok_or_else(|| {
                let groups = Group::ALL.into_iter().map(Group::code);
                choices(groups.chain(marked().map(Concern::code)))
            })
    }
}

impl Policy {
    pub fn new(allow: Vec<Concern>, refuse: Vec<Refuse>) -> Self {
        let mut policy = Self {
            allow: allow.into_iter().collect(),
            ..Self::default()
        };
        for refuse in refuse {
            match refuse {
                Refuse::Concern(concern) => _ = policy.refuse.insert(concern),
                Refuse::Group(group) => _ = policy.refuse_groups.insert(group),
            }
        }
        policy
    }

    /// The worst of what was found that this instance does not take.
    pub fn check(&self, kind: &str, found: &[Finding]) -> Result<(), Refusal> {
        let refused = |finding: &&Finding| {
            let concern = finding.concern;
            self.refuse.contains(&concern) || concern.is_refused() && !self.allow.contains(&concern)
        };
        if let Some(worst) = found.iter().filter(refused).min_by_key(|f| f.concern) {
            return Err(Refusal::Found(worst.clone()));
        }
        match Group::of(kind) {
            Some(group) if self.refuse_groups.contains(&group) => Err(Refusal::Group(group)),
            _ => Ok(()),
        }
    }
}

// ---- Names ----

const PROGRAMS: &[&str] = &[
    "exe", "com", "scr", "pif", "cpl", "dll", "sys", "ocx", "drv", "efi", "xll", "wll", "hta",
    "vbe", "jse", "msc", "gadget", "pyc", "pyo", "class", "dex", "elf", "app", "appimage",
];
const INSTALLERS: &[&str] = &[
    "msi",
    "msp",
    "mst",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "appinstaller",
    "jar",
    "war",
    "ear",
    "apk",
    "apks",
    "xapk",
    "aab",
    "ipa",
    "deb",
    "rpm",
    "pkg",
    "mpkg",
    "crx",
    "xpi",
    "vsix",
    "snap",
    "flatpak",
    "flatpakref",
];
const DISK_IMAGES: &[&str] = &[
    "iso",
    "img",
    "dmg",
    "vhd",
    "vhdx",
    "vmdk",
    "vdi",
    "qcow2",
    "wim",
    "udf",
    "sparseimage",
    "sparsebundle",
];
const SHORTCUTS: &[&str] = &[
    "lnk",
    "url",
    "scf",
    "webloc",
    "inetloc",
    "fileloc",
    "website",
    "application",
    "appref-ms",
    "library-ms",
    "search-ms",
    "searchconnector-ms",
    "settingcontent-ms",
    "jnlp",
    "chm",
    "hlp",
    "iqy",
    "oqy",
    "rqy",
    "dqy",
    "slk",
];
const WITH_MACROS: &[&str] = &[
    "docm", "dotm", "xlsm", "xltm", "xlam", "xla", "pptm", "potm", "ppsm", "ppam", "ppa", "sldm",
];
/// Text that is source code to who writes it, and runs on a double click where the system knows it.
const SCRIPTS: &[&str] = &[
    "bat", "cmd", "ps1", "psm1", "ps1xml", "vbs", "js", "wsf", "wsh", "wsc", "sct", "reg", "inf",
    "py", "pyw", "pyz", "pl", "rb", "ahk", "au3", "command", "tool", "terminal", "desktop",
];
/// What people take a file for that is called `invoice.pdf.js`.
const DECOYS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "csv",
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "mp3", "mp4", "mov", "avi", "wav", "zip",
];

/// A name and its extension in lower case, as Windows takes them: it drops dots and spaces from the end.
fn parts(name: &str) -> Option<(&str, String)> {
    let name = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let (stem, extension) = name.rsplit_once('.')?;
    Some((stem, extension.trim().to_lowercase()))
}

pub(super) fn extension(name: &str) -> String {
    parts(name).map(|(_, end)| end).unwrap_or_default()
}

/// Names that a project has for its texts too: `App.test.js.snap`, the settings of `example.com`, `my_app.app` of
/// Erlang. Only what is not text is refused for them. A program is known by its bytes anyway.
const ALSO_TEXT: &[&str] = &["snap", "com", "app", "drv"];

/// Both readings of a name. Of `a.exe::$DATA` Windows keeps what is before the colon; a browser puts something
/// else in its place.
fn readings(name: &str) -> impl Iterator<Item = &str> {
    [Some(name), name.split_once(':').map(|(start, _)| start)]
        .into_iter()
        .flatten()
}

/// Whether a double click would run it, however its name is dressed.
fn is_script(name: &str) -> bool {
    readings(name).any(|name| SCRIPTS.contains(&extension(name).as_str()))
}

/// What a name says by itself, or beside bytes that are `text`. `Scripts` is for one that would run on a double
/// click if its bytes are text.
pub(super) fn of_name(name: &str, text: bool) -> Option<Concern> {
    readings(name).filter_map(|name| of_part(name, text)).min()
}

fn of_part(name: &str, text: bool) -> Option<Concern> {
    let (stem, end) = parts(name)?;
    let harmless = text && ALSO_TEXT.contains(&end.as_str());
    let is = |list: &[&str]| !harmless && list.contains(&end.as_str());
    if is(PROGRAMS) {
        return Some(Program);
    }
    if is(INSTALLERS) {
        return Some(Installer);
    }
    if is(DISK_IMAGES) {
        return Some(DiskImage);
    }
    if is(SHORTCUTS) {
        return Some(Shortcut);
    }
    if is(WITH_MACROS) {
        return Some(Macros);
    }
    let hidden = stem.chars().rev().take_while(|c| c.is_whitespace()).count() >= 3;
    let decoy = is(SCRIPTS) && DECOYS.contains(&extension(stem).as_str());
    if hidden || decoy {
        return Some(DoubleExtension);
    }
    is(SCRIPTS).then_some(Scripts)
}

/// The name that a file is downloaded under: a script gets one that opens in an editor.
pub fn offered_name(name: &str) -> String {
    if is_script(name) {
        format!("{}.txt", name.trim_end_matches(['.', ' ']))
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_what_would_run() {
        for (name, expected) in [
            ("setup.EXE", Some(Program)),
            ("setup.exe. .", Some(Program)),
            ("setup.exe::$DATA", Some(Program)),
            ("invoice.pdf.exe", Some(Program)),
            ("notes.txt:setup.exe", Some(Program)),
            ("a.jar", Some(Installer)),
            ("a.iso", Some(DiskImage)),
            ("readme.lnk", Some(Shortcut)),
            ("q3.xlsm", Some(Macros)),
            ("invoice.pdf.js", Some(DoubleExtension)),
            ("invoice.pdf          .bat", Some(DoubleExtension)),
            ("invoice.pdf          .html", Some(DoubleExtension)),
            ("build.ps1", Some(Scripts)),
            ("app.test.js", Some(Scripts)),
            ("main.rs", None),
            ("deploy.sh", None),
            ("0001-fix.patch", None),
            ("report.final.pdf", None),
            ("Makefile", None),
            ("", None),
        ] {
            assert_eq!(of_name(name, true), expected, "{name}");
        }
    }

    #[test]
    fn some_names_are_of_texts_too() {
        for (name, otherwise) in [
            ("App.test.js.snap", Installer),
            ("example.com", Program),
            ("my_app.app", Program),
        ] {
            assert_eq!(of_name(name, true), None, "{name}");
            assert_eq!(of_name(name, false), Some(otherwise), "{name}");
        }
        assert_eq!(of_name("a.exe", true), Some(Program));
    }

    #[test]
    fn a_script_is_offered_as_text() {
        for (name, offered) in [
            ("build.ps1", "build.ps1.txt"),
            ("a.BAT ", "a.BAT.txt"),
            // Dressed up to be opened, all the more.
            ("invoice.pdf.js", "invoice.pdf.js.txt"),
            ("report.pdf      .bat", "report.pdf      .bat.txt"),
            ("a.js:b", "a.js:b.txt"),
            ("main.rs", "main.rs"),
            ("log.txt", "log.txt"),
        ] {
            assert_eq!(offered_name(name), offered);
        }
    }

    #[test]
    fn an_instance_allows_and_refuses() {
        let found = |concern| vec![Finding::new(concern)];
        let usual = Policy::default();
        let code = |policy: &Policy, kind, found: &[Finding]| {
            policy
                .check(kind, found)
                .err()
                .map(|refusal| refusal.code())
        };
        let exe = "application/x-elf";
        assert_eq!(code(&usual, exe, &found(Program)), Some("program"));
        assert_eq!(code(&usual, "application/pdf", &found(PdfScripts)), None);
        let own = Policy::new(
            vec![parse_allow("program").unwrap()],
            vec!["pdf_scripts".parse().unwrap(), "video".parse().unwrap()],
        );
        assert_eq!(code(&own, exe, &found(Program)), None);
        assert_eq!(
            code(&own, "application/pdf", &found(PdfScripts)),
            Some("pdf_scripts")
        );
        assert_eq!(code(&own, "video/mp4", &[]), Some("type_not_allowed"));
        assert!(parse_allow("infected").is_err());
        assert!(parse_allow("exe").unwrap_err().contains("disk_image"));
        assert!("program".parse::<Refuse>().is_err());
        // The worst of several is what is told.
        let both = [found(Scripts), found(Encrypted), found(Program)].concat();
        assert_eq!(code(&usual, "application/zip", &both), Some("program"));
        for concern in Concern::ALL {
            assert_eq!(Concern::of_code(concern.code()), Some(concern));
        }
    }
}

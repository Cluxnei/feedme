//! Attached files: a row of tiles, and the window that shows an image larger.

use maud::{Html, html};

use super::{Sample, tag};
use crate::Language;
use crate::service::attachments::Withheld;
use crate::service::attachments::rules::Concern;

pub struct File<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// Where it is, or, if `about`, the page that says what it is before it is downloaded.
    pub href: &'a str,
    pub about: bool,
    pub size: i64,
    /// Its type and what there is to know before opening it, in a word or two.
    pub kind: &'a str,
    pub mark: Option<&'a str>,
    /// Whether it can be shown. Anything else is a download.
    pub image: bool,
    /// The address of a small copy of the image.
    pub thumbnail: Option<&'a str>,
}

/// `340 KB`, `1.2 MB`, or `1,2 MB`, on one line.
pub fn file_size(lang: Language, bytes: i64) -> String {
    let kb = (bytes + 1023) / 1024;
    if kb < 1000 {
        return format!("{kb}\u{a0}KB");
    }
    let mb = format!("{:.1}\u{a0}MB", bytes as f64 / (1024.0 * 1024.0));
    lang.pick(mb.clone(), mb.replace('.', ","))
}

/// What a type is called by people, on its own or before a comma.
pub fn type_words(lang: Language, kind: &str) -> &'static str {
    match kind {
        "text/plain" => lang.pick("Text", "Texto"),
        "text/csv" => lang.pick("CSV table", "Tabela CSV"),
        "application/json" => lang.pick("JSON data", "Dados JSON"),
        "text/html" | "multipart/related" => lang.pick("Web page", "Página web"),
        "image/svg+xml" => lang.pick("SVG drawing", "Desenho SVG"),
        "application/pdf" => lang.pick("PDF document", "Documento PDF"),
        "application/rtf" => lang.pick("RTF document", "Documento RTF"),
        "application/msword"
        | "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            lang.pick("Word document", "Documento do Word")
        }
        "application/vnd.ms-excel"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => {
            lang.pick("Excel workbook", "Planilha do Excel")
        }
        "application/vnd.ms-powerpoint"
        | "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
            lang.pick("PowerPoint slides", "Apresentação do PowerPoint")
        }
        "application/vnd.ms-outlook" => lang.pick("Outlook message", "Mensagem do Outlook"),
        "application/epub+zip" => lang.pick("EPUB book", "Livro EPUB"),
        "application/zip" => lang.pick("Zip archive", "Arquivo zip"),
        "application/gzip" => lang.pick("Gzip archive", "Arquivo gzip"),
        "application/x-tar" => lang.pick("Tar archive", "Arquivo tar"),
        "application/vnd.sqlite3" => lang.pick("SQLite database", "Banco de dados SQLite"),
        "application/x-disk-image" => lang.pick("Disk image", "Imagem de disco"),
        "application/vnd.microsoft.portable-executable" => {
            lang.pick("Windows program", "Programa do Windows")
        }
        "application/x-elf" => lang.pick("Linux program", "Programa do Linux"),
        "application/x-mach-binary" => lang.pick("Mac program", "Programa do Mac"),
        _ if kind.starts_with("application/vnd.oasis") => {
            lang.pick("OpenDocument file", "Documento OpenDocument")
        }
        _ if kind.starts_with("image/") => lang.pick("Image", "Imagem"),
        _ if kind.starts_with("video/") => lang.pick("Video", "Vídeo"),
        _ if kind.starts_with("audio/") => lang.pick("Audio", "Áudio"),
        _ if kind.starts_with("font/") => lang.pick("Font", "Fonte"),
        "application/octet-stream" => lang.pick("Unknown type", "Tipo desconhecido"),
        _ => lang.pick("Other file", "Outro arquivo"),
    }
}

/// A code of `Concern`, or of `Refusal`, in a word or two.
pub fn mark_words(lang: Language, code: &str) -> &'static str {
    use Concern::*;
    let Some(concern) = Concern::of_code(code) else {
        return lang.pick("type not taken here", "tipo não aceito aqui");
    };
    match concern {
        Infected => lang.pick("malware found", "malware encontrado"),
        Program => lang.pick("program", "programa"),
        Installer => lang.pick("installer", "instalador"),
        DiskImage => lang.pick("disk image", "imagem de disco"),
        Shortcut => lang.pick("shortcut", "atalho"),
        Macros => lang.pick("has macros", "tem macros"),
        Disguised => lang.pick("not what it says", "não é o que diz"),
        DoubleExtension => lang.pick("hidden extension", "extensão escondida"),
        Launch => lang.pick("starts programs", "abre programas"),
        Encrypted | PdfPassword => lang.pick("has a password", "tem senha"),
        Damaged => lang.pick("damaged", "danificado"),
        TooComplex => lang.pick("too large to check", "grande demais para verificar"),
        UnknownArchive => lang.pick("cannot be checked", "não dá para verificar"),
        PdfScripts | Scripts => lang.pick("has scripts", "tem scripts"),
        Embedded => lang.pick("has files inside", "tem arquivos dentro"),
        OldOffice => lang.pick("old format", "formato antigo"),
        WebPage => lang.pick("can run scripts", "pode rodar scripts"),
        UnknownType => lang.pick("unknown type", "tipo desconhecido"),
    }
}

/// What a code of `Concern` means for who is about to open the file.
pub fn mark_advice(lang: Language, code: &str) -> &'static str {
    use Concern::*;
    let Some(concern) = Concern::of_code(code) else {
        return "";
    };
    match concern {
        Infected => lang.pick(
            "The antivirus of this server found malware in it.",
            "O antivírus deste servidor encontrou malware nele.",
        ),
        Program => lang.pick(
            "It is a program, or has one inside. Opening it lets it do anything that you can do on your computer.",
            "É um programa, ou tem um dentro. Ao ser aberto, ele pode fazer tudo o que você pode no seu computador.",
        ),
        Installer | DiskImage => lang.pick(
            "It installs programs, or carries them. Opening it lets them do anything that you can do on your computer.",
            "Instala programas, ou traz alguns. Ao ser aberto, eles podem fazer tudo o que você pode no seu computador.",
        ),
        Shortcut => lang.pick(
            "Opening it opens something else, or runs a command.",
            "Ao ser aberto, ele abre outra coisa ou executa um comando.",
        ),
        Macros => lang.pick(
            "It has macros, which are programs. Do not turn them on unless you know who wrote them.",
            "Tem macros, que são programas. Não ative sem saber quem escreveu.",
        ),
        Disguised => lang.pick(
            "What is in it is not what its name says.",
            "O conteúdo não é o que o nome diz.",
        ),
        DoubleExtension => lang.pick(
            "Its name is made to hide its real extension.",
            "O nome foi feito para esconder a extensão de verdade.",
        ),
        Launch => lang.pick(
            "This PDF asks to start a program. Say no.",
            "Este PDF pede para abrir um programa. Não deixe.",
        ),
        Encrypted | PdfPassword => lang.pick(
            "It has a password, so nobody could check what is in it.",
            "Tem senha, então não deu para verificar o que há nele.",
        ),
        Damaged | TooComplex | UnknownArchive => lang.pick(
            "Nobody could check what is in it.",
            "Não deu para verificar o que há nele.",
        ),
        PdfScripts => lang.pick(
            "This PDF has scripts. Open it in the browser, which keeps them in, and not in another program.",
            "Este PDF tem scripts. Abra no navegador, que os mantém presos, e não em outro programa.",
        ),
        Embedded => lang.pick(
            "It has other files inside, which were not all checked. Do not open those that you did not expect.",
            "Tem outros arquivos dentro, que não foram todos verificados. Não abra os que você não esperava.",
        ),
        OldOffice => lang.pick(
            "An Office file of the old format can have macros that a check does not see. Do not turn them on.",
            "Um arquivo do Office no formato antigo pode ter macros que a verificação não vê. Não ative.",
        ),
        Scripts => lang.pick(
            "It has scripts inside that a double click runs.",
            "Tem scripts dentro que um clique duplo executa.",
        ),
        WebPage => lang.pick(
            "It opens in your browser, where it can run scripts and look like any site. Never type a password in it.",
            "Abre no seu navegador, onde pode executar scripts e parecer qualquer site. Nunca digite uma senha nele.",
        ),
        UnknownType => lang.pick(
            "Nobody here could tell what it is.",
            "Não deu para saber o que ele é.",
        ),
    }
}

/// Why nobody can download a file, in a word or two and in a sentence.
pub fn withheld_words(lang: Language, why: Withheld) -> (&'static str, &'static str) {
    match why {
        Withheld::Waiting => (
            lang.pick("waiting for the antivirus", "esperando o antivírus"),
            lang.pick(
                "It can be downloaded once the antivirus of this server has seen it.",
                "Vai dar para baixar quando o antivírus deste servidor tiver verificado.",
            ),
        ),
        Withheld::Infected => (
            lang.pick("malware found", "malware encontrado"),
            lang.pick(
                "The antivirus of this server found malware in it, so nobody can download it.",
                "O antivírus deste servidor encontrou malware nele, então ninguém pode baixar.",
            ),
        ),
    }
}

/// The end of a name, on the tile of a file that has no picture: `PDF`.
fn extension(name: &str) -> String {
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    let short = (1..=4).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric());
    if short {
        end.to_uppercase()
    } else {
        "…".into()
    }
}

/// assets/live.js opens the images in `viewer`. Without it, each is a link to the whole image.
pub fn file_list(lang: Language, files: &[File]) -> Html {
    html! {
        ul.files {
            @for file in files {
                li id={ "file-" (file.id) } {
                    a href=(file.href) title=(file.name) data-image=[file.image.then_some(file.name)] download[!file.image && !file.about] {
                        span.file-tile {
                            @if let Some(thumbnail) = file.thumbnail {
                                // The name is right below.
                                img src=(thumbnail) alt="" loading="lazy";
                            } @else {
                                span aria-hidden="true" { (extension(file.name)) }
                            }
                        }
                        span.file-name { (file.name) }
                    }
                    span.muted { @if !file.image { (file.kind) ", " } (file_size(lang, file.size)) }
                    @if let Some(mark) = file.mark { (tag(mark)) }
                }
            }
        }
    }
}

/// Where images open. One is enough for a page, outside of its live regions.
pub fn viewer(lang: Language) -> Html {
    html! {
        dialog.viewer aria-labelledby="viewer-name" closedby="any" {
            form.row method="dialog" {
                strong #viewer-name {}
                a href="" download { (lang.pick("Download", "Baixar")) }
                button { (lang.pick("Close", "Fechar")) }
            }
            img alt="";
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let file = |id, name, size, kind, mark: Option<&str>, thumbnail: Option<&'static str>| File {
        id,
        name,
        href: thumbnail.unwrap_or("#"),
        about: thumbnail.is_none(),
        size,
        kind: type_words(lang, kind),
        mark: mark.map(|mark| mark_words(lang, mark)),
        image: thumbnail.is_some(),
        thumbnail,
    };
    let files = [
        file(
            "s1",
            lang.pick("symbol.svg", "simbolo.svg"),
            2_400,
            "image/png",
            None,
            Some("/assets/favicon.svg"),
        ),
        file(
            "s2",
            lang.pick(
                "load-report-with-a-long-name.pdf",
                "relatorio-de-carga-com-nome-longo.pdf",
            ),
            1_310_720,
            "application/pdf",
            None,
            None,
        ),
        file("s3", "server.log", 48_000, "text/plain", None, None),
        file(
            "s4",
            lang.pick("report.html", "relatorio.html"),
            91_000,
            "text/html",
            Some("web_page"),
            None,
        ),
    ];
    vec![(
        lang.pick("Files", "Arquivos"),
        html! { (file_list(lang, &files)) (viewer(lang)) },
    )]
}

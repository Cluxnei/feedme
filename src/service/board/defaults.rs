//! What a new board is called, and its columns, in the language of the workspace. From then on they are data: a change here
//! renames nothing that is there.

use super::Kind;
use crate::Language;

/// What texts/ has for the board (`shell.board`) and for the kinds of column (`settings.kind_*`), with a capital letter:
/// `tests/board.rs` compares them. Portuguese keeps the names it had.
const NAMES: [(&str, &str, [&str; 3]); 19] = [
    ("en", "Board", ["To do", "In progress", "Done"]),
    ("pt-BR", "Board", ["A fazer", "Em andamento", "Feito"]),
    ("es", "Tablero", ["Por hacer", "En curso", "Terminado"]),
    ("fr", "Tableau", ["À faire", "En cours", "Terminé"]),
    ("de", "Board", ["Zu erledigen", "In Arbeit", "Fertig"]),
    ("it", "Bacheca", ["Da fare", "In corso", "Fatto"]),
    ("nl", "Bord", ["Te doen", "Bezig", "Klaar"]),
    ("pl", "Tablica", ["Do zrobienia", "W toku", "Gotowe"]),
    ("tr", "Pano", ["Yapılacak", "Devam ediyor", "Tamamlandı"]),
    ("ru", "Доска", ["К выполнению", "В работе", "Готово"]),
    ("uk", "Дошка", ["До виконання", "У роботі", "Готово"]),
    (
        "id",
        "Papan",
        ["Akan dikerjakan", "Sedang dikerjakan", "Selesai"],
    ),
    ("vi", "Bảng", ["Cần làm", "Đang làm", "Đã xong"]),
    ("hi", "बोर्ड", ["करना है", "जारी", "पूरा"]),
    ("ar", "اللوحة", ["للتنفيذ", "قيد التنفيذ", "منجزة"]),
    ("ja", "ボード", ["未着手", "進行中", "完了"]),
    ("ko", "보드", ["할 일", "진행 중", "완료"]),
    ("zh-Hans", "看板", ["待办", "进行中", "已完成"]),
    ("zh-Hant", "看板", ["待辦", "進行中", "已完成"]),
];

fn names(language: Language) -> &'static (&'static str, &'static str, [&'static str; 3]) {
    let of = |code: &str| NAMES.iter().find(|(known, ..)| *known == code);
    // A language that is new in texts/ starts in English until it has a line here.
    of(language.code()).unwrap_or(&NAMES[0])
}

pub(super) fn board(language: Language) -> &'static str {
    names(language).1
}

/// In their order.
pub(super) fn columns(language: Language) -> [(&'static str, Kind); 3] {
    let [todo, doing, done] = names(language).2;
    [(todo, Kind::Todo), (doing, Kind::Doing), (done, Kind::Done)]
}

//! What the search finds in each language of the interface, the excerpt it shows of it, and how entries from before
//! get there.

mod common;

use common::World;
use feedme::db::Home;
use feedme::service::Role;
use feedme::service::board::cards::{self, CardFilter, NewCard};
use feedme::service::search::{self, Entry, Piece, Snippet};
use feedme::{App, Config, page::PageRequest, split};

fn put(app: &App, w: &World, id: &str, title: &str, body: &str) {
    let entry = Entry {
        kind: "page",
        subject_id: id,
        title,
        body,
    };
    app.write(&w.ana, "casa", Role::Member, |tx, access| {
        tx.index(access, entry)
    })
    .unwrap();
}

/// The excerpt of each thing found, with what it marks in brackets.
fn find(app: &App, w: &World, query: &str) -> Vec<String> {
    let all = PageRequest {
        limit: Some(100),
        ..PageRequest::default()
    };
    let found = search::search(app, &w.rui, "casa", query, None, &all).unwrap();
    found.items.iter().map(|hit| marked(&hit.snippet)).collect()
}

fn marked(snippet: &Snippet) -> String {
    let piece = |piece: &Piece| match piece.found {
        true => format!("[{}]", piece.text),
        false => piece.text.clone(),
    };
    snippet.pieces().iter().map(piece).collect()
}

/// Language, text, search, and the excerpt with what is marked in it, or nothing if it is not found.
const FOUND: &[(&str, &str, &str, &str)] = &[
    ("el", "Η Άνοιξη στην πόλη", "ανοιξη", "Η [Άνοιξη] στην πόλη"),
    ("el", "Οι δρόμοι", "ΔΡΟΜΟΙ", "Οι [δρόμοι]"),
    (
        "en",
        "The agent's naïve plan",
        "naive",
        "The agent's [naïve] plan",
    ),
    ("en", "The naive plan", "NAÏVE pl", "The [naive] [plan]"),
    (
        "pt-BR",
        "Configuração do servidor",
        "configuracao serv",
        "[Configuração] do [servidor]",
    ),
    (
        "pt-BR",
        "A configuracao",
        "Configuração",
        "A [configuracao]",
    ),
    (
        "es",
        "Mañana, el pingüino",
        "manana pinguino",
        "[Mañana], el [pingüino]",
    ),
    (
        "fr",
        "Le cœur de l’élève",
        "coeur eleve",
        "Le [cœur] de l’[élève]",
    ),
    ("fr", "Le coeur", "cœur", "Le [coeur]"),
    (
        "de",
        "Die Größe der Straße",
        "grosse strasse",
        "Die [Größe] der [Straße]",
    ),
    ("de", "Die grosse Strasse", "Größe", "Die [grosse] Strasse"),
    ("de", "Die Größe", "groesse", ""),
    (
        "de",
        "Die grosse Strasse",
        "GROẞE Straße",
        "Die [grosse] [Strasse]",
    ),
    (
        "it",
        "La città è più bella",
        "citta piu",
        "La [città] è [più] bella",
    ),
    (
        "nl",
        "Coördinatie van ideeën",
        "coordinatie ideeen",
        "[Coördinatie] van [ideeën]",
    ),
    (
        "pl",
        "Zażółć gęślą jaźń w Łodzi",
        "zazolc lodz",
        "[Zażółć] gęślą jaźń w [Łodzi]",
    ),
    ("pl", "do lodz", "Łódź", "do [lodz]"),
    ("tr", "Irmak ve ırmak", "irmak", "[Irmak] ve [ırmak]"),
    ("tr", "irmak", "IRMAK", "[irmak]"),
    ("tr", "irmak", "ırmak", "[irmak]"),
    ("tr", "İstanbul'da", "istanbul", "[İstanbul]'da"),
    ("tr", "istanbul ışık", "İSTANBUL ISIK", "[istanbul] [ışık]"),
    ("ru", "Новая ёлка", "елка", "Новая [ёлка]"),
    ("ru", "Новая елка", "ЁЛКА", "Новая [елка]"),
    ("ru", "Мой план", "мои", ""),
    (
        "uk",
        "Її ґанок і під'їзд",
        "її ганок",
        "[Її] [ґанок] і під'їзд",
    ),
    ("id", "Pengaturan agen", "pengatur", "[Pengaturan] agen"),
    (
        "vi",
        "Cách cài đặt máy chủ",
        "cai dat",
        "Cách [cài] [đặt] máy chủ",
    ),
    ("vi", "cach cai dat", "Cài Đặt", "cach [cai] [dat]"),
    ("hi", "यह सड़क पर है", "सडक", "यह [सड़क] पर है"),
    ("hi", "यह सडक पर है", "सड़क", "यह [सडक] पर है"),
    (
        "hi",
        "यह सड\u{93c}क पर",
        "स\u{921}\u{93c}क",
        "यह [सड\u{93c}क] पर",
    ),
    ("hi", "किताब", "कताब", ""),
    ("ar", "هذا دَليل جديد", "دليل", "هذا [دَليل] جديد"),
    ("ar", "هذا دليل جديد", "دَلِيل", "هذا [دليل] جديد"),
    ("ar", "إدارة الأعمال", "ادارة الاعمال", "[إدارة] [الأعمال]"),
    ("ar", "ادارة", "إدارة", "[ادارة]"),
    ("ar", "آخر مستشفى", "اخر مستشفي", "[آخر] [مستشفى]"),
    (
        "ja",
        "検索機能を追加しました。",
        "機能",
        "検索[機能]を追加しました。",
    ),
    (
        "ja",
        "検索機能を追加しました。",
        "追",
        "検索機能を[追]加しました。",
    ),
    (
        "ja",
        "検索機能を追加しました。",
        "検索 追加",
        "[検索]機能を[追加]しました。",
    ),
    ("ja", "検索機能を追加しました。", "索能", ""),
    (
        "ja",
        "新しいカードとガード",
        "カード",
        "新しい[カード]とガード",
    ),
    ("ja", "新しいｶｰﾄﾞ", "カード", "新しい[ｶｰﾄﾞ]"),
    ("ko", "에이전트를 추가", "에이전트", "[에이전트를] 추가"),
    (
        "ko",
        "\u{1112}\u{1161}\u{11ab}글 문서",
        "한글",
        "[\u{1112}\u{1161}\u{11ab}글] 문서",
    ),
    (
        "zh-Hans",
        "我们需要搜索功能。",
        "搜索",
        "我们需要[搜索]功能。",
    ),
    (
        "zh-Hans",
        "我们需要搜索功能。",
        "能",
        "我们需要搜索功[能]。",
    ),
    (
        "zh-Hans",
        "我们需要搜索功能。",
        "需要搜索功能",
        "我们[需要搜索功能]。",
    ),
    (
        "zh-Hans",
        "修复FEE案件第3章",
        "FEE案 3",
        "修复[FEE案]件第[3]章",
    ),
    (
        "zh-Hant",
        "搜尋𠮷野家的卡片",
        "搜尋 野",
        "[搜尋]𠮷[野]家的卡片",
    ),
    ("th", "ฉันต้องการค้นหาข้อมูล", "ค้นหา", "ฉันต้องการ[ค้นหา]ข้อมูล"),
    ("th", "ฉันต้องการค้นหาข้อมูล", "ฉ", "[ฉั]นต้องการค้นหาข้อมูล"),
    ("lo", "ຂ້ອຍຕ້ອງການຄົ້ນຫາຂໍ້ມູນ", "ຄົ້ນຫາ", "ຂ້ອຍຕ້ອງການ[ຄົ້ນຫາ]ຂໍ້ມູນ"),
    ("km", "ខ្ញុំចង់ស្វែងរកឯកសារ", "ស្វែងរក", "ខ្ញុំចង់[ស្វែងរក]ឯកសារ"),
    ("my", "ရှာဖွေရန်လိုသည်", "လို", "ရှာဖွေရန်[လို]သည်"),
    // The other examples of docs/api.md.
    ("ja", "東京都の計画", "京都", "東[京都]の計画"),
    ("ja", "ひらがな", "ヒラガナ", ""),
    ("ko", "카드를 추가", "카드", "[카드를] 추가"),
    (
        "da",
        "Rød grød og æbler",
        "rod grod aebler",
        "[Rød] [grød] og [æbler]",
    ),
    ("uk", "Мій гай", "мии", ""),
    ("ar", "مكتبة", "مكتبه", "[مكتبة]"),
    ("hi", "हिँदी", "हिंदी", "[हिँदी]"),
    ("ar", "٢٠٢٦ وثيقة", "2026", "[٢٠٢٦] وثيقة"),
    ("en", "The ﬁle ＡＢＣ", "file abc", "The [ﬁle] [ＡＢＣ]"),
    ("en", "The dashboard", "board", ""),
    ("zh-Hant", "搜尋檔案", "档案", ""),
    ("en", "Done 🎉", "🎉", ""),
];

#[test]
fn a_word_is_found_however_it_is_spelled_and_wherever_it_is() {
    let w = World::new();
    for (at, (language, text, query, excerpt)) in FOUND.iter().enumerate() {
        // In the title and in the text, each alone.
        put(&w.app, &w, "text", "", text);
        put(&w.app, &w, "title", text, "In the title");
        let found = find(&w.app, &w, query);
        let expected = match *excerpt {
            "" => vec![],
            excerpt => vec!["In the title".to_owned(), excerpt.to_owned()],
        };
        assert_eq!(
            found.len(),
            expected.len(),
            "{at} {language}: {query}: {found:?}"
        );
        for one in expected {
            assert!(found.contains(&one), "{at} {language}: {query}: {found:?}");
        }
    }
}

#[test]
fn an_excerpt_shows_the_text_and_not_its_marks() {
    let w = World::new();
    let body = "# Título\n\nO **login** com [a página](https://example.com/pull/77) e `código`.\n\n\
                | Coluna | Outra |\n|---|---|\n| célula | fim |\n\n- [x] feito ![tela](attachment:0197aaaa)";
    put(&w.app, &w, "p", "Página", body);
    let shown = "Título\nO login com a página e código.\nColuna Outra \ncélula fim \nfeito tela";
    let excerpt = |query: &str, mark: &str, with: &str| {
        assert_eq!(
            find(&w.app, &w, query),
            [shown.replace(mark, with)],
            "{query}"
        );
    };
    excerpt("login", "login", "[login]");
    excerpt("celula", "célula", "[célula]");
    excerpt("codigo", "código", "[código]");
    // Where a link leads is found, as it was, and is not shown. The id of a file is not.
    excerpt("pull 77", "", "");
    assert!(find(&w.app, &w, "0197aaaa").is_empty());
    // A price is found and shown as it was written, with no mark of the text around it.
    put(
        &w.app,
        &w,
        "q",
        "Plano",
        "De **$5** a **US$ 10**, já (R$ 25)",
    );
    assert_eq!(
        find(&w.app, &w, "US$ 10"),
        ["De $5 a [US]$ [10], já (R$ 25)"]
    );
}

#[test]
fn a_text_that_begins_with_a_very_long_word_is_found_by_its_title() {
    let w = World::new();
    let hash = "0a1b2c3d".repeat(200);
    put(&w.app, &w, "p", "Checksum", &format!("{hash} of the file"));
    assert_eq!(find(&w.app, &w, "checksum"), [format!("{hash}…")]);
}

#[test]
fn a_word_beside_another_does_not_split_a_character() {
    let w = World::new();
    let text = format!("{0}東\u{e0100}京{0}", "é\u{301}がｶﾞ𠮷".repeat(60));
    put(&w.app, &w, "p", "", &text);
    let found = find(&w.app, &w, "京");
    assert!(found[0].contains("東\u{e0100}[京]é\u{301}"), "{found:?}");
    let inside = found[0].trim_matches('…').replace(['[', ']'], "");
    assert!(
        text.contains(&inside) && !inside.starts_with(['\u{301}', 'ﾞ']),
        "{inside}"
    );
}

#[test]
fn a_list_of_cards_finds_the_same() {
    let w = World::new();
    let new = NewCard {
        title: "ёлка".into(),
        description: "検索機能".into(),
        ..NewCard::default()
    };
    let key = cards::create(&w.app, &w.ana, "casa", new).unwrap().key;
    let listed = |q: &str| {
        let filter = CardFilter {
            q: Some(q.into()),
            ..CardFilter::default()
        };
        cards::list(&w.app, &w.rui, "casa", &filter, &PageRequest::default())
            .unwrap()
            .items
            .len()
    };
    for query in ["елка", "機能", "能", &key, &key.to_lowercase(), "елка 検"] {
        assert_eq!(listed(query), 1, "{query}");
    }
    for query in ["елки", "索能", "", "🎉"] {
        assert_eq!(listed(query), 0, "{query}");
    }
}

// ---- Entries from before ----

/// 1.x had another index, which knows less. The conversion makes the new one of all its entries.
#[test]
fn entries_from_1x_are_found_in_every_spelling() {
    let mut w = World::new();
    for n in 0..250 {
        let title = format!("Page {n}");
        put(&w.app, &w, &format!("p{n}"), &title, "Uma ação e a ёлка");
    }
    put(&w.app, &w, "p1", "Page 1", "Outra ёлка");
    let gone = |tx: &feedme::db::WriteTx, access: &_| tx.unindex(access, "page", "p2");
    w.app.write(&w.ana, "casa", Role::Member, gone).unwrap();

    // Each file numbers its entries for itself, and 1.x has one sequence for all. This one has more than the other.
    for n in 0..300 {
        let title = format!("Card {n}");
        let new = NewCard {
            title,
            ..NewCard::default()
        };
        cards::create(&w.app, &w.root, "loja", new).unwrap();
    }

    // Back to a database of 1.x, with nobody else there, and to this version again.
    let first = w.dir.path().join("test.db");
    let elsewhere = tempfile::tempdir().unwrap();
    let away = Config::new(elsewhere.path().join("test.db"));
    drop(std::mem::replace(&mut w.app, App::open(away).unwrap()));
    split::undo(&Home::new(&first)).unwrap();
    let old = rusqlite::Connection::open(&first).unwrap();
    let sql = "SELECT count(*) FROM search_fts WHERE search_fts MATCH 'acao'";
    let known: i64 = old.query_row(sql, [], |row| row.get(0)).unwrap();
    assert_eq!(known, 248, "1.x finds them too");
    drop(old);
    w.app = App::open(Config::new(&first)).unwrap();

    assert_eq!(find(&w.app, &w, "acao page 249"), ["Uma [ação] e a ёлка"]);
    assert_eq!(find(&w.app, &w, "елка page 249"), ["Uma ação e a [ёлка]"]);
    assert_eq!(find(&w.app, &w, "outra елка"), ["[Outra] [ёлка]"]);
    assert_eq!(find(&w.app, &w, "uma").len(), 100);
    assert!(find(&w.app, &w, "page 2 zzz").is_empty());
    let raw = w.raw_of("casa");
    let check = "INSERT INTO search_words (search_words, rank) VALUES ('integrity-check', 1)";
    raw.execute(check, []).unwrap();
    let words = "SELECT count(*) FROM search_words_docsize";
    let entries = "SELECT count(*) FROM search_entries";
    assert_eq!(w.count(words), w.count(entries));
}

#[test]
fn a_key_finds_its_card_first() {
    let w = World::new();
    // Others repeat it, in words that weigh more than a key at the start of a long title.
    for n in 1..=35 {
        let new = NewCard {
            title: match n {
                3 => "A title of many words, which weigh against each of them".into(),
                _ => "3".into(),
            },
            description: "After CAS-3, cas-3".into(),
            ..NewCard::default()
        };
        cards::create(&w.app, &w.ana, "casa", new).unwrap();
    }
    put(&w.app, &w, "p", "CAS-3", "CAS-3");
    let page = |query: &str, kind: Option<&str>, limit, cursor| {
        let page = PageRequest {
            limit: Some(limit),
            cursor,
        };
        search::search(&w.app, &w.rui, "casa", query, kind, &page).unwrap()
    };
    let all = |query: &str, limit| {
        let (mut ids, mut titles, mut cursor) = (Vec::new(), Vec::new(), None);
        loop {
            let found = page(query, None, limit, cursor);
            for hit in found.items {
                ids.push(hit.id);
                titles.push(hit.title);
            }
            cursor = found.next_cursor;
            if cursor.is_none() {
                return (ids, titles);
            }
        }
    };
    let (ids, titles) = all("CAS-3", 100);
    // Every card, for what it cites, and the page.
    assert_eq!(ids.len(), 36);
    assert!(titles[0].starts_with("CAS-3 A title"), "{titles:?}");
    for (query, limit) in [("cas-3", 1), (" Cas-3 ", 7), ("CAS-3", 35)] {
        assert_eq!(all(query, limit).0, ids, "{query} by {limit}");
    }
    // Only a key alone, and only where cards are asked for.
    let first = |query: &str, kind| page(query, kind, 1, None).items.remove(0).title;
    assert_eq!(first("CAS-3", Some("page")), "CAS-3");
    assert!(first("CAS-3", Some("card")).starts_with("CAS-3 A title"));
    assert!(!first("after CAS-3", None).starts_with("CAS-3 A title"));
    // Of another workspace, it says nothing.
    assert_eq!(page("LOJ-1", None, 10, None).items.len(), 0);
}

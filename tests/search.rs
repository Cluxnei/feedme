//! What the search finds in each language of the interface, the excerpt it shows of it, and how entries from before
//! get there.

mod common;

use common::World;
use feedme::service::board::cards::{self, CardFilter, NewCard};
use feedme::service::search::{self, Entry, Snippet};
use feedme::service::{Access, Role};
use feedme::{App, Config, page::PageRequest};

fn put(app: &App, w: &World, id: &str, title: &str, body: &str) {
    let entry = Entry {
        kind: "page",
        subject_id: id,
        title,
        body,
    };
    app.write(|tx| {
        let access = Access::require(tx, &w.ana, "casa", Role::Member)?;
        tx.index(&access, entry)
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
    let piece = |(found, text): (bool, &str)| match found {
        true => format!("[{text}]"),
        false => text.to_owned(),
    };
    snippet.parts().map(piece).collect()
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

/// Puts the index in the state in which the migration leaves that of an older version.
fn as_before(w: &World) {
    w.raw()
        .execute_batch(
            "INSERT INTO search_words (search_words) VALUES ('delete-all');
             INSERT INTO search_fts (search_fts) VALUES ('rebuild');
             INSERT INTO search_pending SELECT id FROM search_entries;",
        )
        .unwrap();
}

fn assert_done(w: &World) {
    assert_eq!(w.count("SELECT count(*) FROM search_pending"), 0);
    assert_eq!(w.count("SELECT count(*) FROM search_fts_docsize"), 0);
    let raw = w.raw();
    let check = "INSERT INTO search_words (search_words, rank) VALUES ('integrity-check', 1)";
    raw.execute(check, []).unwrap();
    let sound: String = raw
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sound, "ok");
}

#[test]
fn entries_from_before_are_found_while_they_are_indexed_again() {
    let w = World::new();
    for n in 0..250 {
        put(
            &w.app,
            &w,
            &format!("p{n}"),
            &format!("Page {n}"),
            "Uma ação e a ёлка",
        );
    }
    as_before(&w);
    // As before, until its turn comes.
    assert_eq!(find(&w.app, &w, "acao page 249"), ["Uma [ação] e a ёлка"]);
    assert!(find(&w.app, &w, "елка page 249").is_empty());

    // What changes meanwhile is found as it is now, once, and what goes is gone.
    put(&w.app, &w, "p1", "Page 1", "Outra ёлка");
    let gone = |tx: &feedme::db::WriteTx| {
        let access = Access::require(tx, &w.ana, "casa", Role::Member)?;
        tx.unindex(&access, "page", "p2")
    };
    w.app.write(gone).unwrap();
    assert_eq!(find(&w.app, &w, "елка"), ["Outra [ёлка]"]);
    assert_eq!(find(&w.app, &w, "uma").len(), 100);
    let count = |sql: &str| w.count(sql);
    assert_eq!(count("SELECT count(*) FROM search_pending"), 248);

    // Stopped after some of them: the rest is still pending, and all are found.
    w.raw()
        .execute_batch(
            "CREATE TRIGGER stop BEFORE DELETE ON search_pending WHEN old.id = 150
             BEGIN SELECT raise(ABORT, 'killed'); END",
        )
        .unwrap();
    assert!(search::catch_up(&w.app).is_err());
    let left = count("SELECT count(*) FROM search_pending");
    assert!(left > 0 && left < 248, "{left}");
    for n in [0, 3, 149, 150, 249] {
        assert_eq!(find(&w.app, &w, &format!("page {n} a")).len(), 1, "{n}");
    }
    w.raw().execute_batch("DROP TRIGGER stop").unwrap();

    // It goes on with a new start.
    let again = App::open(Config::new(w.dir.path().join("test.db"))).unwrap();
    search::catch_up(&again).unwrap();
    assert_done(&w);
    assert_eq!(find(&w.app, &w, "елка page 249"), ["Uma ação e a [ёлка]"]);
    assert_eq!(find(&w.app, &w, "outra елка").len(), 1);
    assert!(find(&w.app, &w, "page 2 zzz").is_empty());
    // Nothing is left to do.
    search::catch_up(&w.app).unwrap();
    assert_done(&w);
}

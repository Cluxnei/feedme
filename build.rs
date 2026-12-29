//! Embeds the migrations and `assets/` in the binary, so that adding a migration or a
//! stylesheet is adding a file: no list to edit, nothing for parallel branches to conflict on.

#[path = "build/texts.rs"]
mod texts;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn sorted(dir: &str, extension: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("cannot read {dir}: {error}"))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|found| found == extension))
        .collect();
    files.sort();
    files
}

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed=assets");
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    // Of the platform, of a workspace, and of 1.x, whose databases are converted (src/split).
    for (folder, file) in [
        ("migrations/platform", "migrations_platform.rs"),
        ("migrations/workspace", "migrations_workspace.rs"),
        ("migrations", "migrations_1x.rs"),
    ] {
        let mut migrations = String::from("&[\n");
        for path in sorted(folder, "sql") {
            let name = path.file_stem().unwrap().to_str().unwrap();
            // On main after 1.2.0, the last 1.x, and in no release: `undo` has to make what 1.2.0 knows. What it adds is
            // in migrations/workspace.
            if name == "0408_search_words" {
                continue;
            }
            let full = Path::new(&root).join(&path);
            migrations += &format!("    ({name:?}, include_str!({full:?})),\n");
        }
        migrations += "]\n";
        fs::write(out.join(file), migrations).unwrap();
    }

    let css: String = sorted("assets/css", "css")
        .iter()
        .map(|path| fs::read_to_string(path).unwrap())
        .collect();
    let js = fs::read_to_string("assets/live.js").unwrap();
    let mut hasher = DefaultHasher::new();
    let favicon = fs::read_to_string("assets/brand/favicon.svg").unwrap();
    let font = fs::read("assets/font.woff2").unwrap();
    let rich = fs::read_to_string("assets/rich.css").unwrap();
    let later = ["view.css", "view.js", "images.js"]
        .map(|name| fs::read_to_string(format!("assets/{name}")).unwrap());
    let diagram = [
        "diagram/draw.js",
        "diagram/frame.js",
        "diagram/picture.js",
        "vendor/mermaid.txt",
    ]
    .map(|name| fs::read_to_string(format!("assets/{name}")).unwrap());
    let canvas = ["canvas.css", "canvas.js"]
        .map(|name| fs::read_to_string(format!("assets/canvas/{name}")).unwrap());
    (&css, &rich, &js, &later, &diagram, &canvas, &favicon, &font).hash(&mut hasher);
    let version = format!("{:016x}", hasher.finish());
    println!("cargo:rustc-env=ASSET_VERSION={version}");
    // Kept for good by browsers, like the rest, and asked for from the styles, which name it here.
    let css = css.replace(
        "/assets/font.woff2",
        &format!("/assets/font.woff2?v={version}"),
    );
    // Every browser takes it packed, and it is a third of the size.
    let mermaid = fs::File::create(out.join("mermaid.js.gz")).unwrap();
    let mut packer = flate2::write::GzEncoder::new(mermaid, flate2::Compression::best());
    packer
        .write_all(&fs::read("assets/vendor/mermaid.min.js").unwrap())
        .unwrap();
    packer.finish().unwrap();
    fs::write(out.join("app.css"), css).unwrap();

    fs::write(out.join("texts.rs"), texts::generate()).unwrap();

    // The brand goes inline in the pages, to take their colours: only its outlines are needed.
    let outlines = |file: &str, names: &[&str]| {
        let drawing = fs::read_to_string(format!("assets/brand/{file}.svg")).unwrap();
        let found: Vec<&str> = drawing
            .split(" d=\"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap())
            .collect();
        assert_eq!(found.len(), names.len(), "the paths of {file}.svg");
        let view_box = drawing.split("viewBox=\"").nth(1).unwrap();
        let view_box = view_box.split('"').next().unwrap();
        let names = names.iter().zip(found);
        let paths: String = names
            .map(|(name, outline)| format!("({name:?}, {outline:?}), "))
            .collect();
        let constant = file.replace('-', "_").to_uppercase();
        format!("const {constant}: Drawing = ({view_box:?}, &[{paths}]);\n")
    };
    let brand = [
        outlines("lockup-light", &["agent", "bite", "word"]),
        outlines("wordmark-light", &["word"]),
        outlines("symbol-light", &["agent", "bite"]),
        outlines("symbol-hungry-light", &["agent", "served"]),
        outlines("symbol-satisfied", &["agent"]),
        outlines("symbol-idle", &["agent"]),
    ];
    fs::write(out.join("brand.rs"), brand.concat()).unwrap();
}

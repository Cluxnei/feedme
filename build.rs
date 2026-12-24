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
    (&css, &rich, &js, &later, &diagram, &favicon).hash(&mut hasher);
    println!("cargo:rustc-env=ASSET_VERSION={:016x}", hasher.finish());
    // Every browser takes it packed, and it is a third of the size.
    let mermaid = fs::File::create(out.join("mermaid.js.gz")).unwrap();
    let mut packer = flate2::write::GzEncoder::new(mermaid, flate2::Compression::best());
    packer
        .write_all(&fs::read("assets/vendor/mermaid.min.js").unwrap())
        .unwrap();
    packer.finish().unwrap();
    fs::write(out.join("app.css"), css).unwrap();

    fs::write(out.join("texts.rs"), texts::generate()).unwrap();

    // The symbol goes inline in the pages, to take their colours: only its outlines are needed.
    let symbol = fs::read_to_string("assets/brand/symbol-light.svg").unwrap();
    let outlines: Vec<&str> = symbol
        .split(" d=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .collect();
    let [agent, human] = outlines[..] else {
        panic!("assets/brand/symbol-light.svg should have two paths");
    };
    let brand =
        format!("const SYMBOL_AGENT: &str = {agent:?};\nconst SYMBOL_HUMAN: &str = {human:?};\n");
    fs::write(out.join("brand.rs"), brand).unwrap();
}

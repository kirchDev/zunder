use clap::Subcommand;
use zunder::{App, Builtin};
use zunder_reference::Reference;

#[derive(Subcommand)]
enum Tool {
    #[command(subcommand, visible_alias = "i", alias = "internal")]
    Item(Item),
    Info,
    #[command(hide = true)]
    Private,
}

#[derive(Subcommand)]
enum Item {
    #[command(about = ".Display *literal* \\item")]
    Show {
        name: String,
        #[arg(long, visible_alias="order", alias="internal-sort", value_parser=["asc", "desc"])]
        sort: Option<String>,
        #[arg(long, hide = true)]
        secret: bool,
    },
    Write,
}

fn app() -> App<'static, Tool> {
    App::new("demo", "1.0", |_, _| panic!("dispatch"))
        .builtin(Builtin::SelfUpdate, |_, _| panic!("update"))
}

#[test]
fn renders_public_paths_and_literal_help() {
    let tree = app().command().unwrap();
    let pages = Reference::render(&tree);
    assert_eq!(pages, Reference::render(&tree));
    for page in [&pages.markdown, &pages.skill] {
        for text in [
            "demo item show",
            "demo self-update",
            "demo info",
            "aliases: i",
            "<NAME>",
            "--order",
            "--sort",
            "asc",
            "desc",
            "--quiet",
            "    .Display *literal*",
        ] {
            assert!(page.contains(text), "{text}: {page}");
        }
    }
    for text in [
        "demo item show",
        r"\&.Display *literal* \eitem",
        r"\-\-sort",
        "asc",
        "desc",
    ] {
        assert!(pages.man.contains(text), "{text}: {}", pages.man);
    }
    for page in [&pages.markdown, &pages.skill, &pages.man] {
        for hidden in ["secret", "private", "internal"] {
            assert!(!page.contains(hidden), "{page}");
        }
    }
}

#[test]
fn validate_markdown_against_the_live_app() {
    let check = |text: &str| zunder_reference::validate(&app(), &["d"], "docs/guide.md", text);
    let valid = check("Try `d i show 'two words' --order asc`.\n~~~bash\n$ demo item show <NAME> --sort <SORT>\ndemo item show -- --old\n~~~").unwrap();
    assert_eq!(valid.len(), 3);
    assert_eq!(valid[0].line(), 1);
    assert_eq!(valid[1].line(), 3);
    for line in [
        "demo item show a --old-format json",
        "demo item write --sort asc",
        "demo item show a --sort maybe",
        "demo item show <SORT>",
        "demo item show a --sort <NAME>",
        "demo item show a --format yaml",
        "demo private",
        "demo internal show x",
        "demo item show a --internal-sort asc",
        "demo item show a --secret",
        "demo item show $(echo x)",
        "demo item show x | cat",
        "demo item show 'incomplete",
        "demo item show x && demo item write",
        "d gone",
    ] {
        for text in [format!("line\n`{line}`"), format!("```sh\n{line}\n```")] {
            let error = check(&text).unwrap_err();
            assert!(
                error.contains("docs/guide.md:2") && error.len() > 19,
                "{error}"
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn local_edit_after_planning_prevents_every_replacement() {
    use std::fs;
    use zunder_reference::{
        transaction,
        writer::{self, Entry, Image, STATE},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let reference = "docs/reference.md";
    let skill = "skills/demo/SKILL.md";
    for path in [reference, skill, STATE] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "previous").unwrap();
    }
    let entries = [reference, skill, STATE].map(|path| Entry {
        path: path.into(),
        before: writer::read(root, path).unwrap(),
        after: Some(Image {
            text: "new".into(),
            mode: 0o644,
        }),
    });
    fs::write(root.join(skill), "local edit").unwrap();
    let error = transaction::apply(root, &entries, |_| Ok(())).unwrap_err();
    assert!(error.to_string().contains(skill));
    assert_eq!(fs::read(root.join(skill)).unwrap(), b"local edit");
    assert_eq!(fs::read(root.join(reference)).unwrap(), b"previous");
    assert_eq!(fs::read(root.join(STATE)).unwrap(), b"previous");
    assert!(!transaction::pending(root).unwrap());
}

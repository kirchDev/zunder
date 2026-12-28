use clap::{Arg, ArgAction, Command};
use zunder_testing::{SkillDrift, check_skill};

#[test]
fn checks_generated_text_and_literal_examples_without_dispatch() {
    let tree = Command::new("demo").subcommand(
        Command::new("show").arg(Arg::new("all").long("all").action(ArgAction::SetTrue)),
    );
    let render = |tree: &Command| {
        let show = tree.find_subcommand("show").unwrap();
        let flag = show.get_arguments().next().unwrap().get_long().unwrap();
        format!("{} {} --{flag}\n", tree.get_name(), show.get_name())
    };
    let skill =
        "Handwritten $(exit 1)\n<!-- begin -->\ndemo show --all\n<!-- end -->\nMore prose\n";
    let check = |doc: &str, example: &[&str]| {
        check_skill(
            &tree,
            doc,
            ("<!-- begin -->", "<!-- end -->"),
            render,
            &[example],
        )
    };
    let valid = &["demo", "show", "--all"];
    check(skill, valid).unwrap();
    assert_eq!(
        check(&skill.replace("--all", "--old"), valid),
        Err(SkillDrift::Section)
    );
    assert_eq!(
        check(skill, &["demo", "show", "--old"]),
        Err(SkillDrift::Example(1))
    );
    assert_eq!(check(skill, &["demo", "gone"]), Err(SkillDrift::Example(1)));
    assert_eq!(check(&skill.repeat(2), valid), Err(SkillDrift::Markers));
    assert_eq!(
        check(&skill.replace("<!-- end -->", ""), valid),
        Err(SkillDrift::Markers)
    );
}

use zunder_term::{ColorChoice, ColorEnv};

#[test]
fn automatic_color_follows_each_destination_independently() {
    for (out, err) in [(false, true), (true, false)] {
        let color = ColorChoice::Auto;
        let env = ColorEnv::default();
        assert_eq!(color.enabled(env, out), out);
        assert_eq!(color.enabled(env, err), err);
    }
}

#[test]
fn first_matching_override_wins_even_for_redirects() {
    use ColorChoice::*;
    for (choice, no, force, term, tty, expected) in [
        (Always, "1", "", "dumb", false, true),
        (Never, "", "1", "", true, false),
        (Auto, "0", "1", "", true, false),
        (Auto, "false", "true", "", true, false),
        (Auto, "", "0", "xterm", true, false),
        (Auto, "", "false", "dumb", false, true),
        (Auto, "", "1", "dumb", false, true),
        (Auto, "", "", "dumb", true, false),
        (Auto, "", "", "DUMB", true, true),
        (Auto, "", "", "", false, false),
    ] {
        let env = ColorEnv {
            no_color: Some(no.as_ref()),
            force_color: Some(force.as_ref()),
            term: Some(term.as_ref()),
        };
        assert_eq!(choice.enabled(env, tty), expected, "{choice:?} {env:?}");
    }
}

#[test]
fn legacy_keeps_the_tools_decision_through_a_default_switch() {
    // A stdout-based legacy choice can keep interactive stderr plain.
    let env = ColorEnv::default();
    assert!(ColorChoice::Auto.enabled(env, true));
    assert!(!ColorChoice::Legacy(false).enabled(env, true));
    assert!(ColorChoice::Legacy(true).enabled(env, false));
}

#[test]
fn gitignore_sync_legacy_treats_force_color_zero_as_present() {
    let env = ColorEnv {
        force_color: Some("0".as_ref()),
        ..Default::default()
    };
    assert!(ColorChoice::Legacy(true).enabled(env, false));
    assert!(!ColorChoice::Auto.enabled(env, false));
}

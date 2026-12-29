use zunder_version::{BuildIdentity, Version};

#[test]
fn release_components_are_canonical_unsigned_numbers() {
    let parse = |text: &str| text.parse::<Version>();
    assert!(parse("0.9.9").unwrap() < parse("0.10.0").unwrap());
    assert_eq!(parse("1.2.3").unwrap(), parse("1.2.3").unwrap());
    for valid in [
        "0.0.0",
        "0.27.0",
        "0.13.0",
        "0.12.0",
        "18446744073709551615.0.0",
    ] {
        assert_eq!(parse(valid).unwrap().to_string(), valid);
    }
    for bad in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "1..3",
        "1.2.",
        " 1.2.3",
        "1.2.3\n",
        "v1.2.3",
        "bumpthis-v0.12.0",
        "1.2.3+build",
        "+1.2.3",
        "1.٢.3",
        "1.2.x",
        "01.2.3",
        "1.02.3",
        "1.2.03",
        "1.18446744073709551616.3",
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
    assert!(parse(&format!("1.2.{}", "9".repeat(10_000))).is_err());
}

#[test]
fn prereleases_follow_semver_precedence_with_bounded_numeric_identifiers() {
    let ordered = [
        "1.2.2",
        "1.2.3-0",
        "1.2.3-18446744073709551615",
        "1.2.3-A",
        "1.2.3-alpha",
        "1.2.3-alpha.1",
        "1.2.3-alpha.beta",
        "1.2.3-beta",
        "1.2.3-beta.2",
        "1.2.3-beta.11",
        "1.2.3-rc.1",
        "1.2.3",
        "2.0.0-rc.1",
    ];
    let versions = ordered.map(|text| text.parse::<Version>().unwrap());
    for pair in versions.windows(2) {
        assert!(pair[0] < pair[1], "{} < {}", pair[0], pair[1]);
    }
    for text in ["1.2.3-rc.1", "1.2.3-01a", "1.2.3-alpha-2.0", "1.2.3-dev.1"] {
        let version: Version = text.parse().unwrap();
        assert_eq!(version.to_string(), text);
        assert!(version.is_prerelease());
    }
    assert!(!"1.2.3".parse::<Version>().unwrap().is_prerelease());
    for bad in [
        "1.2.3-",
        "1.2.3-.1",
        "1.2.3-rc.",
        "1.2.3-rc..1",
        "1.2.3-rc_1",
        "1.2.3-α",
        "1.2.3-01",
        "1.2.3-rc.01",
        "1.2.3-rc.18446744073709551616",
        "1.2.3-rc.1+build",
        "1.2.3-rc.1 ",
    ] {
        assert!(bad.parse::<Version>().is_err(), "{bad:?}");
    }
}

#[test]
fn release_intent_requires_independent_matching_evidence() {
    for version in ["1.2.3", "1.2.3-rc.1"] {
        let build = BuildIdentity::release(version, Some(version)).unwrap();
        assert!(build.is_release());
        assert_eq!(build.version(), &version.parse::<Version>().unwrap());
        assert_eq!(build.to_string(), version);
    }
    for evidence in [
        None,
        Some(""),
        Some("1.2.4"),
        Some("1.2.3-rc.1"),
        Some("v1.2.3"),
    ] {
        assert!(BuildIdentity::release("1.2.3", evidence).is_err());
    }
    for invalid in ["", "1.2", "1.2.3+build", "1.2.3-dev.1+abcdef0"] {
        assert!(BuildIdentity::release(invalid, Some(invalid)).is_err());
    }
}

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn development_requires_a_verified_count_and_full_commit() {
    let dev = |count, commit| BuildIdentity::development("1.2.3", count, commit);
    let first = dev(Some("42"), HEAD).unwrap();
    assert!(!first.is_release());
    assert_eq!(first.version().to_string(), "1.2.3");
    assert_eq!(
        first.to_string(),
        "1.2.3-dev.42+0123456789abcdef0123456789abcdef01234567"
    );
    assert!(first.to_string().parse::<Version>().is_err());
    assert_eq!(
        dev(Some("0"), HEAD).unwrap().to_string(),
        format!("1.2.3-dev.0+{HEAD}")
    );
    assert!(
        BuildIdentity::release("1.2.3", Some("1.2.3"))
            .unwrap()
            .is_release()
    );
    assert_eq!(dev(Some("42"), HEAD).unwrap(), first);
    for count in [
        None,
        Some(""),
        Some("-1"),
        Some("+1"),
        Some("01"),
        Some("1 "),
        Some("18446744073709551616"),
    ] {
        assert!(dev(count, HEAD).is_err());
    }
    for commit in [
        "",
        "abcdef0",
        &HEAD[1..],
        &format!("{HEAD}a"),
        &HEAD.to_uppercase(),
        &"g".repeat(40),
    ] {
        assert!(dev(Some("1"), commit).is_err());
    }
    for package in ["1.2", "1.2.3-rc.1", "1.2.3+build"] {
        assert!(BuildIdentity::development(package, Some("1"), HEAD).is_err());
    }
}

#[test]
fn legacy_stamps_round_trip_only_as_development_identities() {
    let parse = BuildIdentity::parse_development;
    let generated = BuildIdentity::development("1.2.3", Some("42"), HEAD).unwrap();
    assert_eq!(parse(&generated.to_string()).unwrap(), generated);
    for length in 7..=40 {
        let text = format!("1.2.3-dev.42+{}", &HEAD[..length]);
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed.to_string(), text);
        assert!(!parsed.is_release());
        assert!(BuildIdentity::release(&text, Some(&text)).is_err());
    }
    for bad in [
        "1.2.3",
        "1.2.3-dev.42",
        "1.2.3-dev.+abcdef0",
        "1.2.3-dev.42+",
        "1.2.3-dev.01+abcdef0",
        "1.2.3-dev.-1+abcdef0",
        "1.2.3-dev.1+abcdef",
        "1.2.3-dev.1+abcdefG",
        "1.2.3-dev.1+ABCDEF0",
        "1.2.3-dev.1+abcdef0\n",
        "1.2.3-dev.1+abcdef0+abc",
        "1.2.3-rc.1-dev.1+abcdef0",
        "v1.2.3-dev.1+abcdef0",
        "1.2.3-dev.1+0123456789abcdef0123456789abcdef012345678",
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
}

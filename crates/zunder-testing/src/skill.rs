use clap::Command;

#[derive(Debug, PartialEq, Eq)]
pub enum SkillDrift {
    Markers,
    Section,
    /// One-based index into the supplied literal argument vectors.
    Example(usize),
}

/// Compare one marked section with its renderer and parse literal examples
/// against the same public tree. The caller supplies the document's markers
/// and tokenized invocations. No Markdown or shell code is evaluated.
pub fn check_skill(
    public: &Command,
    document: &str,
    (start, end): (&str, &str),
    render: impl FnOnce(&Command) -> String,
    examples: &[&[&str]],
) -> Result<(), SkillDrift> {
    if start == end || start.is_empty() || end.is_empty() {
        return Err(SkillDrift::Markers);
    }
    let mut section = None;
    let mut offset = 0;
    let mut begin = None;
    for line in document.split_inclusive('\n') {
        let marker = line.trim_end_matches(['\r', '\n']);
        if marker == start && begin.replace(offset + line.len()).is_some() {
            return Err(SkillDrift::Markers);
        }
        if marker == end {
            if section.is_some() {
                return Err(SkillDrift::Markers);
            }
            section = Some(&document[begin.ok_or(SkillDrift::Markers)?..offset]);
        }
        offset += line.len();
    }
    if section.ok_or(SkillDrift::Markers)? != render(public) {
        return Err(SkillDrift::Section);
    }
    for (index, args) in examples.iter().enumerate() {
        if args.first() != Some(&public.get_name())
            || public.clone().try_get_matches_from(*args).is_err()
        {
            return Err(SkillDrift::Example(index + 1));
        }
    }
    Ok(())
}

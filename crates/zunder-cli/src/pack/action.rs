use super::{Pack, Stage};
use crate::{plan, product::Product};
use std::io::{self, Error};

const BEGIN: &str = "# zunder:begin install\n";
const END: &str = "# zunder:end install\n";

fn section(text: &str, body: &str) -> io::Result<String> {
    let block = format!("{BEGIN}{body}{END}");
    if text.matches(BEGIN).count() == 1
        && text.matches(END).count() == 1
        && let Some((before, rest)) = text.split_once(BEGIN)
        && (before.is_empty() || before.ends_with('\n'))
        && let Some((old, after)) = rest.split_once(END)
        && (old.is_empty() || old.ends_with('\n'))
    {
        return Ok(format!("{before}{block}{after}"));
    }
    Err(Error::other("missing or ambiguous Action install section"))
}

impl Pack {
    pub(super) fn action(&self, p: &Product, stage: &mut Stage) -> io::Result<()> {
        let existing = plan::read(&self.project, "action.yml")?.map(|f| f.text);
        let gis = p.bin == "gitignore-sync";
        let action = if p.bin == "bumpthis" {
            let path = "integrations/github/action.sh";
            let script = plan::read(&self.project, path)?
                .map(|f| f.text)
                .unwrap_or_else(|| include_str!("../../templates/bumpthis-action.sh.in").into());
            let script = section(
                &script,
                include_str!("../../templates/bumpthis-install.sh.in"),
            )?;
            stage.write(path, script, 0o755)?;
            existing
                .unwrap_or_else(|| include_str!("../../templates/bumpthis-action.yml.in").into())
        } else {
            let template = existing.unwrap_or_else(|| {
                if gis {
                    include_str!("../../templates/gis-action.yml.in").into()
                } else {
                    format!(
                        r#"name: {bin}
description: Run the verified {bin} release
inputs:
  version:
    description: Release version
    default: latest
runs:
  using: composite
  steps:
# zunder:begin install
# zunder:end install
    - shell: bash
      env:
        BIN: ${{{{ steps.install.outputs.bin }}}}
      run: '"$BIN" --version'
"#,
                        bin = p.bin
                    )
                }
            });
            let token = if gis {
                "        GH_TOKEN: ${{ inputs.token }}\n"
            } else {
                ""
            };
            let runner = if gis {
                r#"        case "$RUNNER_OS:$RUNNER_ARCH" in
          Linux:X64) export _ZUNDER_GIS_PLATFORM=Linux:x86_64 ;;
          Linux:ARM64) export _ZUNDER_GIS_PLATFORM=Linux:aarch64 ;;
          macOS:X64) export _ZUNDER_GIS_PLATFORM=Darwin:x86_64 ;;
          macOS:ARM64) export _ZUNDER_GIS_PLATFORM=Darwin:arm64 ;;
          *) echo "Unsupported runner $RUNNER_OS/$RUNNER_ARCH" >&2; exit 1 ;;
        esac
"#
            } else {
                ""
            };
            let steps = include_str!("../../templates/action-install.yml.in")
                .replace("@bin@", &p.bin)
                .replace("@token@", token)
                .replace("@runner@", runner);
            section(&template, &steps)?
        };
        stage.write("action.yml", action, 0o644)
    }
}

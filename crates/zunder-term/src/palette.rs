/// A truecolor foreground and its explicit ANSI 256 fallback.
#[derive(Clone, Copy)]
pub struct BrandColor(pub [u8; 3], pub u8);

#[derive(Clone, Copy)]
pub struct Palette {
    pub accent: BrandColor,
    pub info: BrandColor,
    pub success: BrandColor,
    pub warning: BrandColor,
    pub error: BrandColor,
}

#[derive(Clone, Copy)]
pub enum Role {
    Accent,
    Info,
    Success,
    Warning,
    Error,
}

impl Palette {
    /// Style one human field after checking permission for its stream.
    pub fn style(self, role: Role, field: &str, truecolor: bool) -> String {
        let BrandColor([r, g, b], index) = match role {
            Role::Accent => self.accent,
            Role::Info => self.info,
            Role::Success => self.success,
            Role::Warning => self.warning,
            Role::Error => self.error,
        };
        let field = crate::sanitize(field);
        if truecolor {
            format!("\x1b[38;2;{r};{g};{b}m{field}\x1b[0m")
        } else {
            format!("\x1b[38;5;{index}m{field}\x1b[0m")
        }
    }
}

//! The text fields of the simulated phone. Each one treats text in its own way.

use crate::tree::Field;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Input {
    Name,
    Password,
    Amount,
    Nickname,
    Code,
    Notes,
    Account,
    Email,
    NewPassword,
    DisplayName,
}

impl Input {
    /// Those on the page "Fields", from top to bottom.
    pub const SHOWN: [Self; 7] = [
        Self::Name,
        Self::Password,
        Self::Amount,
        Self::Nickname,
        Self::Code,
        Self::Notes,
        Self::Account,
    ];

    pub fn hint(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Password => "Password",
            Self::Amount => "Amount",
            Self::Nickname => "Nickname",
            Self::Code => "Code",
            Self::Notes => "Notes",
            Self::Account => "Account",
            Self::Email => "Email",
            Self::NewPassword => "New password",
            Self::DisplayName => "Display name",
        }
    }

    pub fn id(self) -> String {
        self.hint().to_lowercase().replace(' ', "_")
    }

    pub fn field(self) -> Field {
        match self {
            Self::Amount => Field::SetNumber,
            Self::Notes => Field::Paste,
            _ => Field::Set,
        }
    }

    pub fn enabled(self) -> bool {
        self != Self::Account
    }

    pub fn secret(self) -> bool {
        matches!(self, Self::Password | Self::NewPassword)
    }

    /// What the app makes of the text.
    pub fn keeps(self, text: &str) -> String {
        match self {
            Self::Amount => text.chars().filter(char::is_ascii_digit).collect(),
            Self::Nickname => text.chars().take(10).collect(),
            Self::Code => text.to_uppercase(),
            _ => text.into(),
        }
    }
}

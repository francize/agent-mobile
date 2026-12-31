//! The phone as the Skydive session sees it.

use async_trait::async_trait;
use mirror_input::{Button, InputError, InputHandle, TouchPhase};
use skydive_session::{Phase, PhoneButton, PhoneError, PhoneInput};

pub struct AgentPhone(pub InputHandle);

/// The same, and it has a Back button.
pub struct AndroidAgentPhone(pub AgentPhone);

#[async_trait]
impl PhoneInput for AndroidAgentPhone {
    fn input_wait(&self) -> std::time::Duration {
        if self.0.0.borrows_focus() {
            mirror_input::VIRTUAL_TIMEOUT
        } else {
            std::time::Duration::ZERO
        }
    }

    async fn touch(&mut self, phase: Phase, x: f64, y: f64) -> Result<(), PhoneError> {
        self.0.touch(phase, x, y).await
    }

    async fn button(&mut self, button: PhoneButton) -> Result<(), PhoneError> {
        self.0.button(button).await
    }

    async fn key(&mut self, usage: u16) -> Result<(), PhoneError> {
        self.0.key(usage).await
    }

    async fn text(&mut self, text: &str) -> Result<(), PhoneError> {
        self.0.text(text).await
    }

    async fn back(&mut self) -> Result<bool, PhoneError> {
        let pressed = self.0.0.agent_button(Button::Back).await;
        pressed.map(|()| true).map_err(phone_error)
    }
}

#[async_trait]
impl PhoneInput for AgentPhone {
    async fn touch(&mut self, phase: Phase, x: f64, y: f64) -> Result<(), PhoneError> {
        self.0
            .agent_touch(touch_phase(phase), x, y)
            .await
            .map_err(phone_error)
    }

    async fn button(&mut self, button: PhoneButton) -> Result<(), PhoneError> {
        let button = match button {
            PhoneButton::Home => Button::Home,
            PhoneButton::AppSwitcher => Button::AppSwitcher,
        };
        self.0.agent_button(button).await.map_err(phone_error)
    }

    async fn key(&mut self, usage: u16) -> Result<(), PhoneError> {
        self.0.agent_key(usage).await.map_err(phone_error)
    }

    async fn text(&mut self, text: &str) -> Result<(), PhoneError> {
        self.0
            .agent_text(text.to_owned())
            .await
            .map_err(phone_error)
    }
}

pub fn touch_phase(phase: Phase) -> TouchPhase {
    match phase {
        Phase::Down => TouchPhase::Down,
        Phase::Move => TouchPhase::Move,
        Phase::Up => TouchPhase::Up,
        Phase::Cancel => TouchPhase::Cancel,
    }
}

fn phone_error(error: InputError) -> PhoneError {
    match error {
        InputError::Revoked => PhoneError::TakenOver,
        InputError::Refused(why) => PhoneError::Refused(why),
        other => PhoneError::Fatal(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use mirror_input::{AndroidLink, ControlEvent, ControlSession};
    use tokio::io::AsyncReadExt;
    use tokio::sync::mpsc;

    use super::*;

    #[test]
    fn only_unknown_outcomes_are_fatal() {
        assert_eq!(phone_error(InputError::Revoked), PhoneError::TakenOver);
        assert_eq!(
            phone_error(InputError::Refused("lock")),
            PhoneError::Refused("lock")
        );
        for error in [
            InputError::NotConnected,
            InputError::Timeout,
            InputError::Device("gone".into()),
        ] {
            let text = error.to_string();
            assert_eq!(phone_error(error), PhoneError::Fatal(text));
        }
    }

    #[tokio::test]
    async fn only_an_android_phone_has_a_back_button() {
        let (mut phone, near) = tokio::io::duplex(1 << 16);
        let (events, mut ready) = mpsc::unbounded_channel();
        let session = ControlSession::android(AndroidLink::over(near), events);
        while ready.recv().await != Some(ControlEvent::Ready) {}
        session.input().grant_agent();
        assert_eq!(AgentPhone(session.input()).back().await, Ok(false));
        let mut android = AndroidAgentPhone(AgentPhone(session.input()));
        assert_eq!(android.back().await, Ok(true));
        session.close().await;
        drop(android);
        let mut heard = Vec::new();
        phone.read_to_end(&mut heard).await.unwrap();
        // Device, key code, no seq, "4".
        let back = [7, 0, 0, 0, 3, 6, 0, 0, 0, 0, b'4'];
        let presses = heard.windows(back.len()).filter(|seen| *seen == back);
        assert_eq!(presses.count(), 1);
    }
}

//! From a field to the text in it, and Return. Each goes to the phone once.

use mirror_input::{EyesError, Field, LONGEST_PASTE, Mark, Typed, typing_time};

use super::super::find::Hit;
use super::super::{Kit, error, look, words};
use super::field::{self, Found, Place, is_refusal};
use super::{LONGEST, Order, secret};
use crate::protocol::CallError;

const REWRITTEN: &str = "The clipboard of the phone was changed for that: this text is on it now";
const MAY_BE_REWRITTEN: &str = "The clipboard of the phone may have been changed for that";
const TOO_SHORT: &str =
    "A secret as short as this is hidden in other texts only where it stands alone";

/// The field after typing, and what the agent has to know about it.
pub struct Written {
    pub place: Place,
    /// What it said right before that. `None`: nobody can read it.
    pub before: Option<String>,
    pub typed: Typed,
    /// Whole sentences.
    pub notes: Vec<&'static str>,
}

impl Written {
    /// So that nothing repeats what the field says now, if there is a secret in it: from this
    /// call, or from an earlier one, and this text stands behind it.
    pub fn keep_secret(&mut self, order: &Order, kit: &Kit) {
        let before = self.before.as_deref().filter(|_| !order.clear);
        if order.secret || before.is_some_and(|before| kit.secrets.are_in(before)) {
            self.learn(order, kit);
        }
        let text = order.text.trim();
        if order.secret && !text.is_empty() && secret::is_short(text) {
            self.notes.push(TOO_SHORT);
        }
    }

    /// The field in a reading after typing, and what it says there. The next page can have another one in the same
    /// place, and Return is not for that.
    fn follow(&mut self, now: Option<Place>, wanted: Option<String>, order: &Order) -> Typed {
        let Some(now) = now else {
            return Typed::Unknown;
        };
        let says = compare(wanted, now.content(), order);
        let is_it = match says {
            Typed::Same | Typed::InBoxes => true,
            Typed::Differs(_) => false,
            Typed::Unknown => now.may_be(&self.place),
        };
        if is_it {
            self.place = now;
        }
        says
    }

    /// An app may write a secret in its own way, and repeat that. And behind another text it may
    /// be too short to be found there.
    fn learn(&self, order: &Order, kit: &Kit) {
        let now = match &self.typed {
            Typed::Same | Typed::InBoxes => order.result(self.before.as_deref()),
            Typed::Differs(now) => Some(now.clone()),
            Typed::Unknown => None,
        };
        let Some(now) = now.filter(|now| Some(now) != self.before.as_ref()) else {
            return;
        };
        if order.clear || self.before.as_ref().is_none_or(String::is_empty) {
            kit.secrets.add(&now);
        } else if !kit.secrets.are_in(&now) {
            kit.secrets.add_mixed(&now);
        }
    }
}

/// By the shortest way that this field has.
pub async fn write(order: &Order, found: &Found, kit: &mut Kit) -> Result<Written, CallError> {
    let kind = found.place.as_ref().and_then(Place::kind);
    if kit.hands.is_android() && matches!(kind, Some(Field::Set | Field::SetNumber)) {
        // `kind` is from there.
        let place = found.place.clone().unwrap();
        return set(order, found, place, kit).await;
    }
    let limit = match kit.hands.is_android() {
        true => (order.text.len() > LONGEST_PASTE).then(|| too_long(order, &found.hit)),
        false => (typing_time(&order.text) > LONGEST).then(|| too_slow(order, &found.hit)),
    };
    if let Some(why) = limit {
        look::undone(kit, found.before.clone());
        return Err(why);
    }
    let place = field::focus(kit, found).await?;
    match (kit.hands.is_android(), place.kind()) {
        (false, _) => by_keyboard(order, found, place, kit).await,
        // It only became one when it was tapped.
        (true, Some(Field::Set | Field::SetNumber)) => set(order, found, place, kit).await,
        (true, _) => paste(order, found, place, kit).await,
    }
}

async fn set(order: &Order, found: &Found, place: Place, kit: &Kit) -> Result<Written, CallError> {
    let before = place.content().map(str::to_owned);
    let mut notes = Vec::new();
    if before.is_none() && !order.clear {
        notes.push("Nobody can read what was in it before, so that was replaced, not kept");
    }
    let text = match order.clear {
        true => order.text.clone(),
        false => format!("{}{}", before.as_deref().unwrap_or_default(), order.text),
    };
    kit.hands.acts();
    let typed = kit.bare.set_text(place.key(), &text).await;
    let typed = typed.map_err(|why| not_typed(&why, found, &place))?;
    Ok(Written {
        place,
        before,
        typed: judge(typed, Some(text), order),
        notes,
    })
}

/// On an iPhone. The Runner looks once more whether this field has the keyboard.
async fn by_keyboard(
    order: &Order,
    found: &Found,
    place: Place,
    kit: &Kit,
) -> Result<Written, CallError> {
    kit.hands.acts();
    let typed = match order.clear {
        true => kit.bare.set_text(place.key(), &order.text).await,
        false => kit.bare.type_text(place.key(), &order.text).await,
    };
    let typed = typed.map_err(|why| not_typed(&why, found, &place))?;
    let before = place.content().map(str::to_owned);
    let wanted = order.result(before.as_deref());
    // A tap may have put the cursor into the middle of what was there.
    let is_anywhere =
        typed == Typed::Same && !order.clear && before.as_ref().is_some_and(|it| !it.is_empty());
    let mut written = Written {
        place,
        before,
        typed: judge(typed, wanted.clone(), order),
        notes: Vec::new(),
    };
    // Some fields have what they ask for in their name for as long as they are empty, and the Runner looks for the one
    // that Return is for by its name.
    let is_sent_off = order.submit && !matches!(written.typed, Typed::Differs(_));
    if !is_anywhere && !is_sent_off {
        return Ok(written);
    }
    let now = kit.bare.read().await.ok();
    let now = now.and_then(|now| field::again(now, &written.place));
    let says = written.follow(now, wanted, order);
    if is_anywhere {
        written.typed = says;
    }
    Ok(written)
}

/// On Android. The field has the focus, and a paste goes nowhere else.
async fn paste(
    order: &Order,
    found: &Found,
    place: Place,
    kit: &mut Kit,
) -> Result<Written, CallError> {
    match kit.bare.select(place.key(), order.clear).await {
        Ok(true) => {}
        // The cursor is where the tap has put it. Reading back shows whether that was right.
        Ok(false) if !order.clear || place.content() == Some("") => {}
        Ok(false) => {
            let why = "what is in the field cannot be selected, so it cannot be replaced";
            return Err(found.not_ready(&place, &EyesError::FieldRefused(why)));
        }
        // Also when the focus is somewhere else by now: the text would go there.
        Err(why) => return Err(found.not_ready(&place, &why)),
    }
    let before = place.content().map(str::to_owned);
    let mark = kit.bare.mark().await;
    let mark = mark.map_err(|why| found.not_ready(&place, &why))?;
    let mut notes = Vec::new();
    if order.text.is_empty() {
        // In an empty field the key would take away what stands before the field.
        if before.as_deref() != Some("") {
            kit.hands.erase().await?;
        }
    } else {
        let pasted = kit.hands.paste(&order.text).await;
        let pasted = pasted.map_err(|why| words::with_notes(why, &[MAY_BE_REWRITTEN]));
        pasted.map_err(|why| found.not_pasted(&place, why))?;
        notes.push(REWRITTEN);
    }
    let after = kit.bare.settled(mark).await;
    if let Err(why @ (EyesError::NotConnected | EyesError::NotResponding)) = &after {
        return Err(words::with_notes(not_typed(why, found, &place), &notes));
    }
    let mut written = Written {
        place,
        before,
        typed: Typed::Unknown,
        notes,
    };
    let now = after.ok();
    let now = now.and_then(|now| field::after_a_paste(now, &written.place));
    written.typed = written.follow(now, order.result(written.before.as_deref()), order);
    Ok(written)
}

/// The phone compares to the letter.
fn judge(typed: Typed, wanted: Option<String>, order: &Order) -> Typed {
    match typed {
        Typed::Differs(now) => compare(wanted, Some(&now), order),
        typed => typed,
    }
}

fn compare(wanted: Option<String>, now: Option<&str>, order: &Order) -> Typed {
    match (wanted, now) {
        (Some(wanted), Some(now)) if is_same(&wanted, now, &order.text) => Typed::Same,
        (Some(_), Some(now)) => Typed::Differs(now.into()),
        _ => Typed::Unknown,
    }
}

/// An editor of a page ends with an empty line, and keeps spaces with another letter. A field of one line drops the
/// line breaks at the end, which only matters when nothing else was typed.
fn is_same(wanted: &str, now: &str, typed: &str) -> bool {
    let plain = |text: &str| text.replace('\u{a0}', " ").replace("\r\n", "\n");
    let (wanted, now, typed) = (plain(wanted), plain(now), plain(typed));
    let is_break = !typed.is_empty() && without_end(&typed).is_empty();
    without_end(&wanted) == without_end(&now) && (!is_break || now.len() >= wanted.len())
}

fn without_end(text: &str) -> &str {
    text.trim_end_matches('\n')
}

/// Gives the moment before it was pressed.
pub async fn press_return(
    order: &Order,
    found: &Found,
    place: &Place,
    kit: &Kit,
) -> Result<Mark, CallError> {
    let hit = &found.hit;
    let not_pressed = |why: &EyesError| match order.types() {
        true => not_pressed(hit, why),
        false => found.not_ready(place, why),
    };
    let mark = kit.bare.mark().await;
    let mark = mark.map_err(|why| not_pressed(&why))?;
    kit.hands.acts();
    let pressed = kit.bare.submit(Some(place.key())).await;
    pressed.map_err(|why| match (is_refusal(&why), order.types()) {
        (true, _) => not_pressed(&why),
        (false, true) => unsure("The text was typed and Return was sent to", hit, &why),
        (false, false) => unsure("Return was sent to", hit, &why),
    })?;
    Ok(mark)
}

fn not_pressed(hit: &Hit, why: &EyesError) -> CallError {
    error(
        "FIELD_REFUSED",
        format!(
            "The text is in {}, but Return was not pressed: {why}. Do not type it again. Look at \
             the screen for a button that does the same.",
            hit.called
        ),
    )
}

fn not_typed(why: &EyesError, found: &Found, place: &Place) -> CallError {
    match is_refusal(why) {
        true => found.not_ready(place, why),
        false => unsure("The text was sent to", &found.hit, why),
    }
}

/// What the phone said is not repeated, because the text may be in it.
fn unsure(done: &str, hit: &Hit, why: &EyesError) -> CallError {
    let then = match why {
        EyesError::Failed(_) => "reported an error",
        _ => "did not answer",
    };
    error(
        "UNKNOWN_OUTCOME",
        format!(
            "{done} {}, and then the phone {then}, so all of it, a part or nothing may have \
             arrived. Do not send it again. Call observe first and look.",
            hit.called
        ),
    )
}

/// An iPhone gets it letter by letter, and each line takes a moment of its own.
fn too_slow(order: &Order, hit: &Hit) -> CallError {
    error(
        "FIELD_REFUSED",
        format!(
            "Nothing was typed into {}: an iPhone needs about {} seconds for this text, and one \
             call has {}. Send it in several calls, the later ones without clear. About 400 \
             characters fit into one, fewer when there are many short lines.",
            hit.called,
            typing_time(&order.text).as_secs(),
            LONGEST.as_secs()
        ),
    )
}

fn too_long(order: &Order, hit: &Hit) -> CallError {
    error(
        "FIELD_REFUSED",
        format!(
            "Nothing was typed: {} takes at most {LONGEST_PASTE} bytes at once, and this text has \
             {}. Send it in several calls, the later ones without clear.",
            hit.called,
            order.text.len()
        ),
    )
}

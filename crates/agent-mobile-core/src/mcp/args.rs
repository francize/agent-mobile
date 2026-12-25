//! The arguments of the tools: their JSON schema for the agent, and the check of what it sent.
//! Messages name the argument and what belongs there, never what was given: it may be a secret.

use serde_json::{json, Map, Value};

use super::tools;

pub const ROLES: &[&str] = &[
    "button",
    "switch",
    "checkbox",
    "radio",
    "tab",
    "link",
    "text_field",
    "text",
    "image",
    "slider",
    "progress",
    "list",
    "cell",
    "web_view",
    "keyboard",
];

pub struct Arg {
    pub name: &'static str,
    kind: Kind,
    required: bool,
    about: &'static str,
}

pub const fn must(name: &'static str, kind: Kind, about: &'static str) -> Arg {
    Arg {
        name,
        kind,
        required: true,
        about,
    }
}

pub const fn may(name: &'static str, kind: Kind, about: &'static str) -> Arg {
    Arg {
        name,
        kind,
        required: false,
        about,
    }
}

pub enum Kind {
    Text,
    Flag,
    /// From, to.
    Number(u32, u32),
    /// The same without a fraction, which the helper would refuse.
    Whole(u32, u32),
    OneOf(&'static [&'static str]),
    /// Left, top, right, bottom on the screen.
    Area,
    /// The coordinates of a path, as in SVG.
    ViewBox,
    /// A place on the screen.
    Spot,
    /// A spot, or a control by its text.
    Target,
    /// A control to look for. A point does not say what should be there.
    Control,
    /// Calls of other tools.
    Steps,
    /// One that may be a step.
    StepTool,
    /// Whatever that tool takes.
    StepArgs,
}

const OBSERVATION: Arg = must(
    "observation_id",
    Kind::Text,
    "The latest one, which showed the place.",
);
const BY_ID: &[Arg] = &[must("id", Kind::Text, "Id from the developer of the app.")];
const BY_REF: &[Arg] = &[
    OBSERVATION,
    must("ref", Kind::Text, "Ref of a control in it."),
];
const BY_POINT: &[Arg] = &[
    OBSERVATION,
    must("x", Kind::Number(0, 1), "0 is the left edge, 1 the right."),
    must("y", Kind::Number(0, 1), "0 is the top edge, 1 the bottom."),
];
const BY_LABEL: &[Arg] = &[
    must("label", Kind::Text, "Its text, or a part of it."),
    may("role", Kind::OneOf(ROLES), "Only controls of this role."),
    may(
        "same_row_as",
        Kind::Text,
        "Only controls in one row with this text.",
    ),
];
const SPOTS: &[&[Arg]] = &[BY_ID, BY_REF, BY_POINT];
const TARGETS: &[&[Arg]] = &[BY_LABEL, BY_ID, BY_REF, BY_POINT];
const CONTROLS: &[&[Arg]] = &[BY_LABEL, BY_ID, BY_REF];
const STEP: &[Arg] = &[
    must("tool", Kind::StepTool, "Name of the tool."),
    may(
        "args",
        Kind::StepArgs,
        "Its arguments, as in a call of its own.",
    ),
];

pub fn schema(args: &[Arg]) -> Value {
    let properties = args.iter().map(|arg| (arg.name.to_string(), arg.schema()));
    let required = args.iter().filter(|arg| arg.required).map(|arg| arg.name);
    json!({
        "type": "object",
        "properties": properties.collect::<Map<_, _>>(),
        "required": required.collect::<Vec<_>>(),
        "additionalProperties": false,
    })
}

/// What goes to the app: the same, with every target spelled out.
pub fn check(args: &[Arg], given: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let is_known = |name: &str| args.iter().any(|arg| arg.name == name);
    if let Some(name) = given
        .keys()
        .find(|name| !is_known(name) && get(given, name).is_some())
    {
        return Err(format!("there is no argument `{name}`, {}", takes(args)));
    }
    let mut checked = Map::new();
    for arg in args {
        if let Some(value) = get(given, arg.name) {
            checked.insert(arg.name.into(), arg.check(value)?);
        } else if arg.required {
            return Err(format!("`{}` is missing", arg.name));
        }
    }
    Ok(checked)
}

/// `null` counts as left out, whatever its name: some clients fill in every field that they know.
fn get<'a>(given: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    given.get(name).filter(|value| !value.is_null())
}

fn takes(args: &[Arg]) -> String {
    let names: Vec<_> = args.iter().map(|arg| format!("`{}`", arg.name)).collect();
    match names.is_empty() {
        true => "it takes none".into(),
        false => format!("it takes {}", names.join(", ")),
    }
}

impl Arg {
    fn schema(&self) -> Value {
        let mut schema = self.kind.schema();
        schema["description"] = self.about.into();
        schema
    }

    fn check(&self, value: &Value) -> Result<Value, String> {
        let checked = self.kind.check(value);
        checked.map_err(|problem| format!("`{}` {problem}", self.name))
    }
}

impl Kind {
    fn schema(&self) -> Value {
        match self {
            Self::Text => json!({"type": "string"}),
            Self::Flag => json!({"type": "boolean"}),
            Self::Number(min, max) => json!({"type": "number", "minimum": min, "maximum": max}),
            Self::Whole(min, max) => json!({"type": "integer", "minimum": min, "maximum": max}),
            Self::OneOf(names) => json!({"type": "string", "enum": names}),
            Self::Area => four(Self::Number(0, 1).schema()),
            Self::ViewBox => four(json!({"type": "number"})),
            Self::Spot => json!({"anyOf": shapes(SPOTS)}),
            Self::Target => text_or(TARGETS),
            Self::Control => text_or(CONTROLS),
            Self::Steps => json!({"type": "array", "minItems": 1, "items": schema(STEP)}),
            Self::StepTool => json!({"type": "string", "enum": tools::step_names()}),
            Self::StepArgs => json!({"type": "object"}),
        }
    }

    fn check(&self, value: &Value) -> Result<Value, String> {
        match self {
            Self::Text => keep(value, value.is_string(), "has to be a string"),
            Self::Flag => keep(value, value.is_boolean(), "has to be true or false"),
            Self::Number(min, max) => keep(
                value,
                is_within(value, *min, *max),
                &format!("has to be a number from {min} to {max}"),
            ),
            Self::Whole(min, max) => whole(value, *min, *max),
            Self::OneOf(names) => is_one_of(value, names),
            Self::Area => keep(
                value,
                is_four(value, |number| is_within(number, 0, 1)),
                "has to be [left, top, right, bottom], each from 0 to 1",
            ),
            Self::ViewBox => keep(
                value,
                is_four(value, Value::is_number),
                "has to be [min x, min y, width, height]",
            ),
            Self::Spot => fit(SPOTS, value),
            Self::Target => fit_text_or(TARGETS, value),
            Self::Control => fit_text_or(CONTROLS, value),
            Self::Steps => check_steps(value),
            Self::StepTool => is_one_of(value, &tools::step_names()),
            Self::StepArgs => keep(value, value.is_object(), "has to be an object"),
        }
    }
}

fn four(number: Value) -> Value {
    json!({"type": "array", "items": number, "minItems": 4, "maxItems": 4})
}

fn shapes(shapes: &[&[Arg]]) -> Vec<Value> {
    shapes.iter().map(|shape| schema(shape)).collect()
}

fn text_or(others: &[&[Arg]]) -> Value {
    let mut any = vec![json!({"type": "string", "description": "Its text."})];
    any.extend(shapes(others));
    json!({"anyOf": any})
}

fn keep(value: &Value, fits: bool, wanted: &str) -> Result<Value, String> {
    fits.then(|| value.clone()).ok_or_else(|| wanted.into())
}

fn is_within(value: &Value, min: u32, max: u32) -> bool {
    let range = f64::from(min)..=f64::from(max);
    value.as_f64().is_some_and(|number| range.contains(&number))
}

/// Some clients write 800 as 800.0.
fn whole(value: &Value, min: u32, max: u32) -> Result<Value, String> {
    let number = value.as_f64().filter(|number| number.fract() == 0.0);
    match number.filter(|_| is_within(value, min, max)) {
        Some(number) => Ok(json!(number as u64)),
        None => Err(format!("has to be a whole number from {min} to {max}")),
    }
}

fn is_one_of(value: &Value, names: &[&str]) -> Result<Value, String> {
    let known = value.as_str().is_some_and(|name| names.contains(&name));
    keep(
        value,
        known,
        &format!("has to be one of {}", names.join(", ")),
    )
}

fn is_four(value: &Value, fits: impl Fn(&Value) -> bool) -> bool {
    let numbers = value.as_array();
    numbers.is_some_and(|numbers| numbers.len() == 4 && numbers.iter().all(fits))
}

fn fit_text_or(others: &[&[Arg]], value: &Value) -> Result<Value, String> {
    match value {
        Value::String(label) => Ok(json!({"label": label})),
        _ => fit(others, value),
    }
}

/// Checks against the one shape that has everything it needs, so that the message is about it.
fn fit(shapes: &[&[Arg]], value: &Value) -> Result<Value, String> {
    let given = value.as_object();
    let shape = shapes.iter().find(|shape| {
        let mut needed = shape.iter().filter(|arg| arg.required);
        needed.all(|arg| given.is_some_and(|given| get(given, arg.name).is_some()))
    });
    let (Some(shape), Some(given)) = (shape, given) else {
        let ways: Vec<_> = shapes.iter().map(|shape| needs(shape)).collect();
        return Err(format!(
            "has to be an object with {}",
            ways.join(", or with ")
        ));
    };
    check(shape, given)
        .map(Value::Object)
        .map_err(|problem| format!("does not fit: {problem}"))
}

fn needs(shape: &[Arg]) -> String {
    let needed = shape.iter().filter(|arg| arg.required);
    needed.map(|arg| arg.name).collect::<Vec<_>>().join(" and ")
}

fn check_steps(value: &Value) -> Result<Value, String> {
    let steps = value.as_array().filter(|steps| !steps.is_empty());
    let steps = steps.ok_or("has to be a list with at least one step")?;
    let checked = steps.iter().zip(1..).map(|(step, number)| {
        check_step(step).map_err(|problem| format!("is wrong in step {number}: {problem}"))
    });
    checked.collect::<Result<Vec<_>, _>>().map(Value::Array)
}

fn check_step(step: &Value) -> Result<Value, String> {
    let step = step
        .as_object()
        .ok_or("it has to be an object with tool and args")?;
    let mut step = check(STEP, step)?;
    let tool = step["tool"].as_str().and_then(tools::find);
    let none = Map::new();
    let given = step.get("args").and_then(Value::as_object).unwrap_or(&none);
    let args = check(tool.map_or(&[], |tool| tool.args), given)?;
    step.insert("args".into(), args.into());
    Ok(step.into())
}

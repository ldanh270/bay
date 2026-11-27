use std::collections::BTreeMap;

pub(crate) type Environment = BTreeMap<String, String>;

pub(crate) fn interpolate(input: &str, env: &Environment) -> Result<String, String> {
    expand(input, env, true, 0)
}

pub(crate) fn interpolate_env(input: &str, env: &Environment) -> Result<String, String> {
    expand(input, env, false, 0)
}

fn expand(
    input: &str,
    env: &Environment,
    escape_for_config: bool,
    depth: u8,
) -> Result<String, String> {
    if depth > 64 {
        return Err("variable expansion is nested too deeply".into());
    }
    let mut rest = input;
    let mut output = String::with_capacity(input.len());
    while let Some((prefix, after)) = rest.split_once('$') {
        output.push_str(prefix);
        if let Some(tail) = after.strip_prefix('$') {
            output.push_str(if escape_for_config { "$$" } else { "$" });
            rest = tail;
        } else if let Some(expression) = after.strip_prefix('{') {
            let end = expression_end(expression).ok_or("unterminated variable expression")?;
            output.push_str(&resolve(&expression[..end], env, escape_for_config, depth)?);
            rest = &expression[end + 1..];
        } else {
            let length = name_length(after);
            if length == 0 {
                output.push('$');
            } else {
                output.push_str(env.get(&after[..length]).map_or("", String::as_str));
            }
            rest = &after[length..];
        }
    }
    output.push_str(rest);
    Ok(output)
}

fn expression_end(input: &str) -> Option<usize> {
    let mut nesting = 0;
    for (index, byte) in input.bytes().enumerate() {
        match byte {
            b'{' if index > 0 && input.as_bytes()[index - 1] == b'$' => nesting += 1,
            b'}' if nesting == 0 => return Some(index),
            b'}' => nesting -= 1,
            _ => {}
        }
    }
    None
}

fn name_length(input: &str) -> usize {
    input
        .bytes()
        .enumerate()
        .take_while(|(index, byte)| {
            *byte == b'_' || byte.is_ascii_alphabetic() || (*index > 0 && byte.is_ascii_digit())
        })
        .count()
}

fn resolve(
    expression: &str,
    env: &Environment,
    escape_for_config: bool,
    depth: u8,
) -> Result<String, String> {
    let length = name_length(expression);
    if length == 0 {
        return Err("invalid variable name in Compose interpolation".into());
    }
    let (name, suffix) = expression.split_at(length);
    let value = env.get(name).map(String::as_str);
    if suffix.is_empty() {
        return Ok(value.unwrap_or_default().into());
    }
    let (test_empty, operation) = suffix
        .strip_prefix(':')
        .map_or((false, suffix), |tail| (true, tail));
    let present = value.is_some_and(|value| !test_empty || !value.is_empty());
    let argument = operation
        .get(1..)
        .ok_or("invalid Compose interpolation operator")?;
    let expand_argument = || expand(argument, env, escape_for_config, depth + 1);
    match operation.as_bytes()[0] {
        b'-' if !present => expand_argument(),
        b'+' if present => expand_argument(),
        b'+' => Ok(String::new()),
        b'?' if !present => {
            let message = expand_argument()?;
            Err(format!(
                "required variable {name} is missing or empty: {message}"
            ))
        }
        b'-' | b'?' => Ok(value.unwrap_or_default().into()),
        _ => Err(format!("invalid interpolation operator for {name}")),
    }
}

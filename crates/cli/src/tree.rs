//! The command tree. It reads command lines and prints help the way Cobra
//! did for the releases before the Rust version, so scripts and shell
//! completions people installed then keep working.
use crate::io::Io;
use anyhow::{Result, anyhow, bail};
use std::collections::BTreeMap;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    Text,
    Int,
    Number,
    /// May be given several times.
    List,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Text(String),
    Int(i64),
    Number(f64),
    List(Vec<String>),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Bool(v) => write!(f, "{v}"),
            Value::Text(v) => f.write_str(v),
            Value::Int(v) => write!(f, "{v}"),
            Value::Number(v) => write!(f, "{v}"),
            Value::List(v) => write!(f, "[{}]", csv(v)),
        }
    }
}

/// One line of comma-separated values.
pub fn csv(fields: &[String]) -> String {
    let quoted = fields.iter().map(|field| {
        if field == r"\." || field.starts_with(char::is_whitespace) || field.contains([',', '"', '\r', '\n']) {
            format!("\"{}\"", field.replace('"', "\"\""))
        } else {
            field.clone()
        }
    });
    quoted.collect::<Vec<_>>().join(",")
}

#[derive(Clone)]
pub struct Flag {
    pub name: String,
    pub short: Option<char>,
    pub kind: Kind,
    pub default: String,
    pub usage: String,
    pub required: bool,
}

impl Flag {
    pub fn new(name: &str, kind: Kind, default: &str, usage: impl Into<String>) -> Flag {
        Flag { name: name.into(), short: None, kind, default: default.into(), usage: usage.into(), required: false }
    }

    fn parse(&self, text: &str) -> Result<Value, &'static str> {
        Ok(match self.kind {
            Kind::Bool => Value::Bool(match text {
                "1" | "t" | "T" | "true" | "TRUE" | "True" => true,
                "0" | "f" | "F" | "false" | "FALSE" | "False" => false,
                _ => return Err("must be true or false"),
            }),
            Kind::Text => Value::Text(text.into()),
            Kind::Int => Value::Int(integer(text).ok_or("must be an integer")?),
            Kind::Number => Value::Number(text.parse().map_err(|_| "must be a number")?),
            Kind::List => Value::List(vec![text.into()]),
        })
    }

    fn unset(&self) -> Value {
        match self.kind {
            Kind::List => Value::List(vec![]),
            Kind::Int | Kind::Number | Kind::Bool if self.default.is_empty() => self.parse("0").expect("zero is a value"),
            _ => self.parse(&self.default).expect("a default is a value"),
        }
    }

    /// The flag as errors name it.
    fn title(&self) -> String {
        match self.short {
            Some(short) => format!("-{short}, --{}", self.name),
            None => format!("--{}", self.name),
        }
    }

    fn left(&self) -> String {
        let name = if self.short.is_some() { self.title() } else { format!("    {}", self.title()) };
        let value = match self.kind {
            Kind::Bool => "[=true|false]",
            Kind::Text => " string",
            Kind::Int => " int",
            Kind::Number => " float",
            Kind::List => " stringArray",
        };
        format!("  {name}{value}")
    }

    fn right(&self) -> String {
        let default = match self.kind {
            _ if self.default.is_empty() => String::new(),
            Kind::Text => format!(" (default {:?})", self.default),
            _ => format!(" (default {})", self.default),
        };
        format!("{}{default}", self.usage)
    }
}

/// 12, -12, 0x1f, 0b101, 0o17 or 017.
fn integer(text: &str) -> Option<i64> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let lower = digits.to_lowercase();
    let prefixed = [("0x", 16), ("0b", 2), ("0o", 8), ("0", 8)].into_iter().find_map(|(p, radix)| Some((lower.strip_prefix(p).filter(|d| !d.is_empty())?, radix)));
    let (digits, radix) = prefixed.unwrap_or((&lower, 10));
    if digits.starts_with(['+', '-']) {
        return None;
    }
    i64::from_str_radix(&format!("{sign}{digits}"), radix).ok()
}

/// What each flag is set to, and whether the person set it.
type Values = BTreeMap<String, (Value, bool)>;

/// How many arguments a command takes.
#[derive(Clone, Copy, PartialEq)]
pub enum Args {
    /// A group of commands, which takes none of its own.
    Group,
    None,
    Exactly(usize),
    AtLeast(usize),
    AtMost(usize),
    Between(usize, usize),
}

pub type Running<'a> = Pin<Box<dyn Future<Output = Result<()>> + 'a>>;

/// What a command does.
pub trait Action {
    fn start<'a>(&'a self, call: &'a Call) -> Running<'a>;
}

impl<F: AsyncFn(&Call) -> Result<()>> Action for F {
    fn start<'a>(&'a self, call: &'a Call) -> Running<'a> {
        Box::pin(self(call))
    }
}

/// What a shell should do after the suggestions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Directive {
    Default = 0,
    Error = 1,
    NoFiles = 4,
}

/// Suggests a command's arguments, given those already typed.
pub type Complete = fn(&[String]) -> (Vec<String>, Directive);

pub fn no_files(_: &[String]) -> (Vec<String>, Directive) {
    (vec![], Directive::NoFiles)
}

pub struct Cmd {
    /// Its name and arguments.
    pub usage: String,
    pub short: String,
    pub long: String,
    pub example: String,
    pub args: Args,
    pub hidden: bool,
    /// Whether its usage line leaves out "[flags]".
    pub bare: bool,
    pub flags: Vec<Flag>,
    /// Flags its subcommands take too.
    pub shared: Vec<Flag>,
    /// Flags that cannot be combined.
    pub exclusive: Vec<[&'static str; 2]>,
    pub complete: Option<Complete>,
    pub action: Option<Box<dyn Action>>,
    pub commands: Vec<Cmd>,
}

pub fn group(usage: &str, short: &str, commands: Vec<Cmd>) -> Cmd {
    let mut group = Cmd {
        usage: usage.into(),
        short: short.into(),
        long: String::new(),
        example: String::new(),
        args: Args::Group,
        hidden: false,
        bare: false,
        flags: vec![],
        shared: vec![],
        exclusive: vec![],
        complete: None,
        action: None,
        commands,
    };
    group.commands.sort_by(|a, b| a.name().cmp(b.name()));
    group
}

pub fn cmd(usage: &str, short: &str, args: Args, action: impl Action + 'static) -> Cmd {
    Cmd { args, action: Some(Box::new(action)), ..group(usage, short, vec![]) }
}

impl Cmd {
    pub fn name(&self) -> &str {
        self.usage.split(' ').next().unwrap_or_default()
    }

    pub fn long(self, long: impl Into<String>) -> Cmd {
        Cmd { long: long.into(), ..self }
    }

    pub fn example(self, example: &str) -> Cmd {
        Cmd { example: example.into(), ..self }
    }

    pub fn hidden(self, hidden: bool) -> Cmd {
        Cmd { hidden, ..self }
    }

    fn with(mut self, flag: Flag) -> Cmd {
        self.flags.push(flag);
        self
    }

    pub fn flag(self, name: &str, usage: impl Into<String>) -> Cmd {
        self.with(Flag::new(name, Kind::Bool, "", usage))
    }

    /// A flag that is on unless it is set to false.
    pub fn flag_on(self, name: &str, usage: &str) -> Cmd {
        self.with(Flag::new(name, Kind::Bool, "true", usage))
    }

    pub fn yes(self, usage: &str) -> Cmd {
        self.with(Flag { short: Some('y'), ..Flag::new("yes", Kind::Bool, "", usage) })
    }

    pub fn text(self, name: &str, default: &str, usage: impl Into<String>) -> Cmd {
        self.with(Flag::new(name, Kind::Text, default, usage))
    }

    /// A number; default 0 is not shown.
    pub fn int(self, name: &str, default: i64, usage: &str) -> Cmd {
        let default = if default == 0 { String::new() } else { default.to_string() };
        self.with(Flag::new(name, Kind::Int, &default, usage))
    }

    pub fn number(self, name: &str, usage: &str) -> Cmd {
        self.with(Flag::new(name, Kind::Number, "", usage))
    }

    pub fn list(self, name: &str, usage: impl Into<String>) -> Cmd {
        self.with(Flag::new(name, Kind::List, "", usage))
    }

    /// Makes the last flag a required one.
    pub fn required(mut self) -> Cmd {
        self.flags.last_mut().expect("a flag comes first").required = true;
        self
    }

    /// A text flag that every command below takes too.
    pub fn shared(mut self, name: &str, usage: &str) -> Cmd {
        self.shared.push(Flag::new(name, Kind::Text, "", usage));
        self
    }

    pub fn exclusive(mut self, a: &'static str, b: &'static str) -> Cmd {
        self.exclusive.push([a, b]);
        self
    }

    pub fn has_flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f.name == name)
    }
}

/// One run of a command.
pub struct Call {
    pub path: String,
    pub args: Vec<String>,
    values: Values,
    pub io: Arc<Io>,
    pub cancel: CancellationToken,
}

impl Call {
    /// A call of a command that stands on its own.
    #[cfg(test)]
    pub fn for_test(cmd: Cmd, args: &[&str], io: Arc<Io>) -> Call {
        let flags = Place(vec![&cmd]).flags(false);
        let mut values = unset(&flags);
        let args = parse(&flags, &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(), &mut values).unwrap();
        Call { path: cmd.name().into(), args, values, io, cancel: CancellationToken::new() }
    }

    fn value(&self, name: &str) -> &(Value, bool) {
        self.values.get(name).unwrap_or_else(|| panic!("{} has no --{name}", self.path))
    }

    /// Whether the person gave the flag.
    pub fn given(&self, name: &str) -> bool {
        self.value(name).1
    }

    pub fn on(&self, name: &str) -> bool {
        matches!(self.value(name).0, Value::Bool(true))
    }

    pub fn text(&self, name: &str) -> String {
        self.value(name).0.to_string()
    }

    pub fn int(&self, name: &str) -> i64 {
        if let Value::Int(v) = self.value(name).0 { v } else { panic!("--{name} is not a number") }
    }

    pub fn number(&self, name: &str) -> f64 {
        if let Value::Number(v) = self.value(name).0 { v } else { panic!("--{name} is not a number") }
    }

    pub fn list(&self, name: &str) -> Vec<String> {
        if let Value::List(v) = &self.value(name).0 { v.clone() } else { panic!("--{name} is not a list") }
    }

    /// Every flag the person gave.
    pub fn all_given(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.values.iter().filter(|(_, (_, given))| *given).map(|(name, (value, _))| (name, value))
    }
}

/// A command and the ones it is in, from the program itself.
#[derive(Clone)]
pub struct Place<'t>(pub Vec<&'t Cmd>);

impl<'t> Place<'t> {
    pub fn cmd(&self) -> &'t Cmd {
        self.0.last().expect("the program is always there")
    }

    pub fn path(&self) -> String {
        self.0.iter().map(|c| c.name()).collect::<Vec<_>>().join(" ")
    }

    /// Flags the command itself has, by name.
    pub fn local(&self, help: bool) -> Vec<Flag> {
        let cmd = self.cmd();
        let mut flags: Vec<_> = cmd.flags.iter().chain(&cmd.shared).cloned().collect();
        if help {
            flags.push(Flag { short: Some('h'), ..Flag::new("help", Kind::Bool, "", format!("help for {}", cmd.name())) });
        }
        flags.sort_by(|a, b| a.name.cmp(&b.name));
        flags
    }

    /// Flags it takes from the commands it is in.
    fn inherited(&self) -> Vec<Flag> {
        let mut flags: Vec<_> = self.0[..self.0.len() - 1].iter().flat_map(|c| &c.shared).cloned().collect();
        flags.sort_by(|a, b| a.name.cmp(&b.name));
        flags
    }

    fn flags(&self, help: bool) -> Vec<Flag> {
        let mut flags = [self.local(help), self.inherited()].concat();
        flags.sort_by(|a, b| a.name.cmp(&b.name));
        flags
    }

    pub fn usage_line(&self) -> String {
        let parents = Place(self.0[..self.0.len() - 1].to_vec()).path();
        let line = format!("{parents} {}", self.cmd().usage);
        let line = line.trim_start().to_owned();
        if self.cmd().bare || line.contains("[flags]") { line } else { line + " [flags]" }
    }

    fn usage(&self) -> String {
        let cmd = self.cmd();
        let mut text = String::from("Usage:");
        if cmd.action.is_some() {
            text += &format!("\n  {}", self.usage_line());
        }
        let commands: Vec<_> = cmd.commands.iter().filter(|c| !c.hidden).collect();
        if !commands.is_empty() {
            text += &format!("\n  {} [command]", self.path());
        }
        if !cmd.example.is_empty() {
            text += &format!("\n\nExamples:\n{}", cmd.example);
        }
        if !commands.is_empty() {
            let width = cmd.commands.iter().map(|c| c.name().len()).max().unwrap_or(0).max(11);
            text += "\n\nAvailable Commands:";
            for c in &commands {
                text += &format!("\n  {:<width$} {}", c.name(), c.short);
            }
        }
        text += &format!("\n\nFlags:\n{}", flag_lines(&self.local(true)));
        if !self.inherited().is_empty() {
            text += &format!("\n\nGlobal Flags:\n{}", flag_lines(&self.inherited()));
        }
        if !commands.is_empty() {
            text += &format!("\n\nUse \"{} [command] --help\" for more information about a command.", self.path());
        }
        text + "\n"
    }

    pub fn help(&self) -> String {
        let cmd = self.cmd();
        let about = if cmd.long.is_empty() { &cmd.short } else { &cmd.long };
        format!("{}\n\n{}", about.trim_end(), self.usage())
    }

    fn call(&self, args: Vec<String>, values: Values, io: &Arc<Io>, cancel: &CancellationToken) -> Call {
        Call { path: self.path(), args, values, io: io.clone(), cancel: cancel.clone() }
    }

    fn check(&self, args: &[String], values: &Values) -> Result<()> {
        let n = args.len();
        match self.cmd().args {
            Args::None if n > 0 => bail!("unknown command {:?} for {:?}", args[0], self.path()),
            Args::Exactly(want) if n != want => bail!("accepts {want} arg(s), received {n}"),
            Args::AtLeast(want) if n < want => bail!("requires at least {want} arg(s), only received {n}"),
            Args::AtMost(want) if n > want => bail!("accepts at most {want} arg(s), received {n}"),
            Args::Between(low, high) if n < low || n > high => bail!("accepts between {low} and {high} arg(s), received {n}"),
            _ => {}
        }
        let given = |name: &str| values.get(name).is_some_and(|(_, given)| *given);
        let missing: Vec<_> = self.flags(false).into_iter().filter(|f| f.required && !given(&f.name)).map(|f| f.name).collect();
        if !missing.is_empty() {
            bail!("required flag(s) \"{}\" not set", missing.join("\", \""));
        }
        let mut pairs = self.cmd().exclusive.clone();
        pairs.sort_by_key(|p| p.join(" "));
        for pair in pairs {
            if pair.iter().all(|name| given(name)) {
                let mut set = pair;
                set.sort();
                bail!("if any flags in the group [{}] are set none of the others can be; [{}] were all set", pair.join(" "), set.join(" "));
            }
        }
        Ok(())
    }
}

/// The help lines of flags sorted by name.
pub fn flag_lines(flags: &[Flag]) -> String {
    let width = flags.iter().map(|f| f.left().len()).max().unwrap_or(0);
    let lines: Vec<_> = flags.iter().map(|f| format!("{:<width$}   {}", f.left(), f.right())).collect();
    lines.join("\n")
}

/// Whether arg is a flag whose value is the next argument.
fn takes_next(arg: &str, flags: &[Flag]) -> bool {
    let known = |found: Option<&Flag>| found.is_some_and(|f| f.kind == Kind::Bool);
    if arg.contains('=') {
        return false;
    }
    match arg.strip_prefix("--") {
        Some(name) => !known(flags.iter().find(|f| f.name == name)),
        None => arg.len() == 2 && arg.starts_with('-') && !known(flags.iter().find(|f| f.short == arg.chars().nth(1))),
    }
}

/// Where the first argument that is no flag or flag value is.
fn first_word(args: &[String], flags: &[Flag]) -> Option<usize> {
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        if arg == "--" {
            return None;
        }
        if takes_next(arg, flags) {
            if args.len() - at <= 2 {
                return None;
            }
            at += 1;
        } else if !arg.is_empty() && !arg.starts_with('-') {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// The command that args name, and the arguments left for it.
pub fn find<'t>(root: &'t Cmd, args: &[String]) -> Result<(Place<'t>, Vec<String>)> {
    let (mut place, mut rest) = (Place(vec![root]), args.to_vec());
    while let Some(at) = first_word(&rest, &place.flags(false)) {
        let Some(next) = place.cmd().commands.iter().find(|c| c.name() == rest[at]) else {
            if place.0.len() == 1 {
                bail!("unknown command {:?} for {:?}{}", rest[at], root.name(), suggestions(root, &rest[at]));
            }
            break;
        };
        rest.remove(at);
        place.0.push(next);
    }
    Ok((place, rest))
}

fn suggestions(root: &Cmd, typed: &str) -> String {
    let typed = typed.to_lowercase();
    let near = |c: &&Cmd| !c.hidden && c.name() != "help" && (distance(&typed, c.name()) <= 2 || c.name().starts_with(&typed));
    let names: String = root.commands.iter().filter(near).map(|c| format!("\t{}\n", c.name())).collect();
    if names.is_empty() { names } else { format!("\n\nDid you mean this?\n{names}") }
}

/// How many letters to change, add or leave out to turn a into b.
fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut diagonal = i;
        row[0] = i + 1;
        for (j, y) in b.bytes().enumerate() {
            let cost = if x == y { diagonal } else { 1 + diagonal.min(row[j]).min(row[j + 1]) };
            diagonal = row[j + 1];
            row[j + 1] = cost;
        }
    }
    row[b.len()]
}

/// Reads flags into values and returns the other arguments.
fn parse(flags: &[Flag], args: &[String], values: &mut Values) -> Result<Vec<String>> {
    let mut set = |flag: &Flag, text: &str| {
        let value = flag.parse(text).map_err(|why| anyhow!("invalid argument {text:?} for {:?} flag: {why}", flag.title()))?;
        match (values.get_mut(&flag.name), value) {
            (Some((Value::List(all), given @ true)), Value::List(more)) => {
                all.extend(more);
                *given = true;
            }
            (_, value) => drop(values.insert(flag.name.clone(), (value, true))),
        }
        anyhow::Ok(())
    };
    let mut words = vec![];
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            words.extend(args.cloned());
            break;
        }
        if let Some(name) = arg.strip_prefix("--") {
            if name.starts_with(['-', '=']) {
                bail!("bad flag syntax: {arg}");
            }
            let (name, value) = name.split_once('=').map_or((name, None), |(n, v)| (n, Some(v)));
            let flag = flags.iter().find(|f| f.name == name).ok_or_else(|| anyhow!("unknown flag: --{name}"))?;
            match value {
                Some(value) => set(flag, value)?,
                None if flag.kind == Kind::Bool => set(flag, "true")?,
                None => set(flag, args.next().ok_or_else(|| anyhow!("flag needs an argument: --{name}"))?)?,
            }
        } else if let Some(letters) = arg.strip_prefix('-').filter(|l| !l.is_empty()) {
            let mut left = letters;
            while let Some(letter) = left.chars().next() {
                let flag = flags.iter().find(|f| f.short == Some(letter)).ok_or_else(|| anyhow!("unknown shorthand flag: {letter:?} in -{left}"))?;
                left = &left[letter.len_utf8()..];
                match left.strip_prefix('=').filter(|v| !v.is_empty()) {
                    Some(value) => {
                        set(flag, value)?;
                        left = "";
                    }
                    None => set(flag, "true")?, // every one-letter flag is a yes or no
                }
            }
        } else {
            words.push(arg.clone());
        }
    }
    Ok(words)
}

fn unset(flags: &[Flag]) -> Values {
    flags.iter().map(|f| (f.name.clone(), (f.unset(), false))).collect()
}

/// Runs one command line.
pub async fn run(root: &Cmd, args: &[String], io: &Arc<Io>, cancel: &CancellationToken) -> Result<()> {
    if let Some(described) = args.first().and_then(|a| ["__completeNoDesc", "__complete"].iter().position(|c| c == a)) {
        return complete(root, &args[1..], described == 1, io);
    }
    let (place, rest) = find(root, args)?;
    let flags = place.flags(true);
    let mut values = unset(&flags);
    let words = parse(&flags, &rest, &mut values).map_err(crate::invalid)?;
    if values["help"].0 == Value::Bool(true) {
        return io.print(&place.help());
    }
    if place.0.len() == 2 && place.cmd().name() == "help" {
        match find(root, &words) {
            Ok((about, _)) => io.print(&about.help())?,
            Err(_) => io.say(&format!("Unknown help topic [{}]\n{}", words.iter().map(|w| format!("`{w}`")).collect::<Vec<_>>().join(" "), Place(vec![root]).usage().trim_end())),
        }
        return Ok(());
    }
    let Some(action) = &place.cmd().action else {
        return io.print(&place.help());
    };
    place.check(&words, &values)?;
    action.start(&place.call(words, values, io, cancel)).await
}

/// Answers a shell that asks how the last argument could go on.
fn complete(root: &Cmd, args: &[String], described: bool, io: &Io) -> Result<()> {
    if args.is_empty() {
        bail!("requires at least 1 arg(s), only received 0");
    }
    let (found, directive) = suggest(root, args).unwrap_or_else(|e| {
        io.say(&format!("[Error] {e:#}"));
        (vec![], Directive::Default)
    });
    for suggestion in found {
        let line = if described { &suggestion } else { suggestion.split('\t').next().unwrap_or_default() };
        io.print(&format!("{}\n", line.trim()))?;
    }
    io.print(&format!(":{}\n", directive as u8))?;
    let name = match directive {
        Directive::Default => "ShellCompDirectiveDefault",
        Directive::Error => "ShellCompDirectiveError",
        Directive::NoFiles => "ShellCompDirectiveNoFileComp",
    };
    io.say(&format!("Completion ended with directive: {name}"));
    Ok(())
}

fn suggest(root: &Cmd, args: &[String]) -> Result<(Vec<String>, Directive)> {
    let (typed, before) = args.split_last().expect("checked by the caller");
    let (place, mut rest) = find(root, before).map_err(|_| anyhow!("unable to find a command for arguments: [{}]", before.join(" ")))?;
    let (cmd, flags) = (place.cmd(), place.flags(true));

    // The value of a flag, written as --flag=value or as its own argument.
    let named = |text: &str| match text.strip_prefix("--") {
        Some(name) => flags.iter().find(|f| f.name == name),
        None => flags.iter().find(|f| f.short.is_some() && f.short == text.chars().last()),
    };
    let mut for_value = false;
    let mut problem = None;
    let value_of = if typed.starts_with('-') { typed.split_once('=').map(|(name, _)| name.to_owned()) } else { rest.last().filter(|a| a.len() > 1 && a.starts_with('-') && *a != "--" && !a.contains('=')).cloned() };
    if let Some(name) = value_of {
        match named(&name) {
            Some(flag) if typed.starts_with('-') => for_value = flag.kind != Kind::Bool || typed.contains('='),
            Some(flag) if flag.kind != Kind::Bool => {
                for_value = true;
                rest.pop();
            }
            Some(_) => {}
            None => problem = Some(anyhow!("Subcommand '{}' does not support flag '{}'", cmd.name(), name.trim_start_matches('-'))),
        }
    }
    let mut values = unset(&flags);
    let words = parse(&flags, &rest, &mut values).map_err(|e| anyhow!("Error while parsing flags from args [{}]: {e:#}", rest.join(" ")))?;
    let ended = parse(&flags, &[&rest[..], &["--".to_owned()]].concat(), &mut unset(&flags)).is_ok_and(|w| w.len() > words.len());
    if let Some(problem) = problem.filter(|_| !ended) {
        return Err(problem);
    }
    let given = |name: &str| values.get(name).is_some_and(|(_, given)| *given);
    if given("help") {
        return Ok((vec![], Directive::NoFiles));
    }
    if for_value && !ended {
        return Ok((vec![], Directive::Default));
    }

    let excluded = |name: &str| cmd.exclusive.iter().any(|pair| pair.contains(&name) && pair.iter().any(|other| *other != name && given(other)));
    let ordered = [place.inherited(), place.local(true)].concat();
    let flag_names = |wanted: &dyn Fn(&Flag) -> bool| -> Vec<String> {
        let fitting = ordered.iter().filter(|f| wanted(f) && !excluded(&f.name));
        let names = fitting.flat_map(|f| [Some(format!("--{}", f.name)), f.short.map(|s| format!("-{s}"))].into_iter().flatten().map(|n| (n, &f.usage)));
        names.filter(|(n, _)| n.starts_with(typed.as_str())).map(|(n, usage)| format!("{n}\t{usage}")).collect()
    };
    let mut found = flag_names(&|f| f.required && !given(&f.name));
    if typed.starts_with('-') && !typed.contains('=') && !ended {
        if found.is_empty() {
            found = flag_names(&|f| f.kind == Kind::List || !given(&f.name));
        }
        return Ok((found, Directive::NoFiles));
    }
    let mut directive = Directive::Default;
    if words.is_empty() && !cmd.flags.iter().any(|f| given(&f.name)) && !cmd.commands.is_empty() {
        let names = cmd.commands.iter().filter(|c| !c.hidden && c.name().starts_with(typed.as_str()));
        found.splice(0..0, names.map(|c| format!("{}\t{}", c.name(), c.short)));
        directive = Directive::NoFiles;
    }
    if place.0.len() == 2 && cmd.name() == "help" {
        let topics = find(root, &words).map(|(about, _)| about.cmd().commands.iter().filter(|c| !c.hidden && c.name().starts_with(typed.as_str())).map(|c| format!("{}\t{}", c.name(), c.short)).collect());
        return Ok((topics.unwrap_or_default(), Directive::NoFiles));
    }
    if let Some(complete) = cmd.complete {
        let (more, after) = complete(&words);
        found.extend(more);
        directive = after;
    }
    Ok((found, directive))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandId {
    Help,
    Model,
    Status,
    Context,
    Tools,
    Skills,
    Memory,
    Sessions,
    Clear,
    Rollback,
    Config,
    Quit,
    Trace,
    Guard,
    Cron,
    Plugin,
    GatewaySetup,
}

#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    pub id: CommandId,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub description: &'static str,
    pub available_while_running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCommand {
    pub id: CommandId,
    pub name: String,
    pub args: String,
    pub used_slash: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    Empty,
    Command(ParsedCommand),
    Unknown { name: String, used_slash: bool },
    Message(String),
}

const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: CommandId::Help,
        name: "help",
        aliases: &["?"],
        description: "Show available commands",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Model,
        name: "model",
        aliases: &[],
        description: "Show the active model",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Status,
        name: "status",
        aliases: &["stats"],
        description: "Show run, token, and session status",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Context,
        name: "context",
        aliases: &[],
        description: "Show the current context stack",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Tools,
        name: "tools",
        aliases: &[],
        description: "Show registered tools and permissions",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Skills,
        name: "skills",
        aliases: &[],
        description: "Open skills view or manager",
        available_while_running: false,
    },
    CommandSpec {
        id: CommandId::Memory,
        name: "memory",
        aliases: &[],
        description: "Show persistent memory files",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Sessions,
        name: "sessions",
        aliases: &[],
        description: "Show session summary",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Clear,
        name: "clear",
        aliases: &[],
        description: "Clear conversation history",
        available_while_running: false,
    },
    CommandSpec {
        id: CommandId::Rollback,
        name: "rollback",
        aliases: &[],
        description: "Rollback the latest file checkpoint",
        available_while_running: false,
    },
    CommandSpec {
        id: CommandId::Config,
        name: "config",
        aliases: &[],
        description: "Show runtime configuration",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Quit,
        name: "quit",
        aliases: &["exit", "q"],
        description: "Exit agent-rs",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Trace,
        name: "trace",
        aliases: &[],
        description: "Show the last run trace",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Guard,
        name: "guard",
        aliases: &[],
        description: "Show guardrail configuration",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Cron,
        name: "cron",
        aliases: &[],
        description: "Show cron jobs",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::Plugin,
        name: "plugin",
        aliases: &[],
        description: "Show installed plugins",
        available_while_running: true,
    },
    CommandSpec {
        id: CommandId::GatewaySetup,
        name: "gw-setup",
        aliases: &["gateway-setup"],
        description: "Configure gateway platform credentials",
        available_while_running: false,
    },
];

pub fn all_commands() -> &'static [CommandSpec] {
    COMMANDS
}

pub fn find_command(name: &str) -> Option<&'static CommandSpec> {
    let needle = normalize_name(name);
    COMMANDS.iter().find(|spec| {
        spec.name == needle.as_str() || spec.aliases.iter().any(|alias| *alias == needle.as_str())
    })
}

pub fn filter_commands(prefix: &str) -> Vec<&'static CommandSpec> {
    let prefix = normalize_name(prefix.trim_start_matches('/'));
    if prefix.is_empty() {
        return COMMANDS.iter().collect();
    }

    COMMANDS
        .iter()
        .filter(|spec| {
            spec.name.starts_with(&prefix)
                || spec.aliases.iter().any(|alias| alias.starts_with(&prefix))
        })
        .collect()
}

pub fn parse_input(input: &str) -> ParseOutcome {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return ParseOutcome::Empty;
    }

    if let Some(rest) = trimmed.strip_prefix('/') {
        let (name, args) = split_command(rest);
        if name.is_empty() {
            return ParseOutcome::Empty;
        }
        return match find_command(name) {
            Some(spec) => ParseOutcome::Command(ParsedCommand {
                id: spec.id,
                name: spec.name.to_string(),
                args: args.to_string(),
                used_slash: true,
            }),
            None => ParseOutcome::Unknown {
                name: name.to_string(),
                used_slash: true,
            },
        };
    }

    let lower = normalize_name(trimmed);
    if let Some(spec) = find_command(&lower) {
        return ParseOutcome::Command(ParsedCommand {
            id: spec.id,
            name: spec.name.to_string(),
            args: String::new(),
            used_slash: false,
        });
    }

    ParseOutcome::Message(trimmed.to_string())
}

fn split_command(input: &str) -> (&str, &str) {
    let trimmed = input.trim();
    match trimmed.find(|c: char| c.is_whitespace()) {
        Some(idx) => {
            let (name, rest) = trimmed.split_at(idx);
            (name, rest.trim())
        }
        None => (trimmed, ""),
    }
}

fn normalize_name(name: &str) -> String {
    name.trim().trim_start_matches('/').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slash_command_with_args() {
        let parsed = parse_input("/model gpt-4o");
        assert_eq!(
            parsed,
            ParseOutcome::Command(ParsedCommand {
                id: CommandId::Model,
                name: "model".into(),
                args: "gpt-4o".into(),
                used_slash: true,
            })
        );
    }

    #[test]
    fn parses_aliases() {
        let parsed = parse_input("/?");
        assert!(matches!(
            parsed,
            ParseOutcome::Command(ParsedCommand {
                id: CommandId::Help,
                ..
            })
        ));
    }

    #[test]
    fn reports_unknown_slash_command() {
        assert_eq!(
            parse_input("/unknown now"),
            ParseOutcome::Unknown {
                name: "unknown".into(),
                used_slash: true,
            }
        );
    }

    #[test]
    fn treats_empty_input_as_empty() {
        assert_eq!(parse_input("  "), ParseOutcome::Empty);
        assert_eq!(parse_input("/ "), ParseOutcome::Empty);
    }

    #[test]
    fn keeps_legacy_commands_compatible() {
        assert!(matches!(
            parse_input("rollback"),
            ParseOutcome::Command(ParsedCommand {
                id: CommandId::Rollback,
                used_slash: false,
                ..
            })
        ));
        assert!(matches!(
            parse_input("clear"),
            ParseOutcome::Command(ParsedCommand {
                id: CommandId::Clear,
                used_slash: false,
                ..
            })
        ));
    }

    #[test]
    fn non_command_text_is_a_message() {
        assert_eq!(
            parse_input("clear the cache in this codebase"),
            ParseOutcome::Message("clear the cache in this codebase".into())
        );
    }

    #[test]
    fn filters_palette_candidates() {
        let names: Vec<&str> = filter_commands("/con")
            .iter()
            .map(|spec| spec.name)
            .collect();
        assert_eq!(names, vec!["context", "config"]);
    }
}

use super::{McpBackend, McpServer, json_rpc_error, json_rpc_ok};
use anyhow::Result;
use kopipe_core::{
    BuiltinContext, CustomPlaceholder, KopipeConfig, PlaceholderKind, Snippet, contains_secret,
    expand_template, extract_custom_placeholders,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use ulid::Ulid;

const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

struct Prompt {
    name: String,
    description: String,
    snippet: Snippet,
}

impl<B: McpBackend> McpServer<B> {
    /// The settings to serve prompts with, or None if prompts must look unsupported.
    /// Unreadable settings count as None because they may turn prompts off.
    pub(super) fn prompt_config(&self) -> Option<KopipeConfig> {
        if self.options.bundle_only {
            return None;
        }
        self.backend.history_config().ok().filter(|cfg| cfg.mcp.expose_prompts)
    }

    pub(super) fn handle_prompts_list(&self, id: Value, cfg: &KopipeConfig) -> Value {
        let Ok(prompts) = self.prompts(cfg) else {
            return json_rpc_error(id, INTERNAL_ERROR, "Cannot read snippets".into());
        };
        let prompts: Vec<Value> = prompts
            .iter()
            .map(|prompt| {
                let arguments: Vec<Value> = placeholders(&prompt.snippet).map(|p| argument(&p)).collect();
                json!({ "name": prompt.name, "description": prompt.description, "arguments": arguments })
            })
            .collect();
        json_rpc_ok(id, json!({ "prompts": prompts }))
    }

    pub(super) fn handle_prompts_get(&self, id: Value, params: &Value, cfg: &KopipeConfig) -> Value {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return json_rpc_error(id, INVALID_PARAMS, "Missing prompt name".into());
        };
        let Ok(prompts) = self.prompts(cfg) else {
            return json_rpc_error(id, INTERNAL_ERROR, "Cannot read snippets".into());
        };
        let Some(prompt) = prompts.into_iter().find(|prompt| prompt.name == name) else {
            return json_rpc_error(id, INVALID_PARAMS, format!("Unknown prompt: {name}"));
        };
        let Ok(mut values) = serde_json::from_value::<Option<BTreeMap<String, String>>>(params["arguments"].clone())
            .map(Option::unwrap_or_default)
        else {
            return json_rpc_error(id, INVALID_PARAMS, "Prompt arguments must be strings".into());
        };
        // Some clients send a blank for each field left empty. Those keep the snippet's default.
        values.retain(|_, value| !value.trim().is_empty());
        let missing: Vec<String> = placeholders(&prompt.snippet)
            .filter(|p| is_required(p) && !values.contains_key(&p.name))
            .map(|p| p.name)
            .collect();
        if !missing.is_empty() {
            let missing = missing.join(", ");
            return json_rpc_error(id, INVALID_PARAMS, format!("Missing required arguments: {missing}"));
        }

        // An agent did not copy what is on the clipboard, so `{{clipboard}}` stays blank.
        let ctx = BuiltinContext { hostname: self.backend.hostname().unwrap_or_default(), ..Default::default() };
        let text = expand_template(&prompt.snippet.body, &values, &ctx);
        // The arguments can complete a secret that the snippet alone does not contain.
        if contains_secret(&text, &cfg.privacy) {
            return json_rpc_error(id, INVALID_PARAMS, "Prompt withheld because it may contain a secret".into());
        }
        json_rpc_ok(
            id,
            json!({
                "description": prompt.description,
                "messages": [{ "role": "user", "content": { "type": "text", "text": text } }]
            }),
        )
    }

    fn prompts(&self, cfg: &KopipeConfig) -> Result<Vec<Prompt>> {
        let bundle = self.backend.list_snippets("")?;
        let folders: HashMap<Ulid, String> = bundle.folders.into_iter().map(|f| (f.id, f.name)).collect();
        let allowed: Vec<String> = cfg.mcp.prompt_folders.iter().map(|name| name.trim().to_lowercase()).collect();
        let snippets: Vec<(Snippet, Option<&String>)> = bundle
            .snippets
            .into_iter()
            .map(|snippet| {
                let folder = snippet.folder_id.and_then(|id| folders.get(&id));
                (snippet, folder)
            })
            .filter(|(snippet, folder)| {
                let folder_name = folder.map_or("General", |name| name.as_str());
                !snippet.is_image()
                    && (allowed.is_empty() || allowed.contains(&folder_name.trim().to_lowercase()))
                    && ![Some(&snippet.title), Some(&snippet.body), snippet.shortcut_keyword.as_ref(), *folder]
                        .into_iter()
                        .flatten()
                        .any(|text| contains_secret(text, &cfg.privacy))
            })
            .collect();

        let keyword = |snippet: &Snippet| snippet.shortcut_keyword.as_deref().map(slug).filter(|s| !s.is_empty());
        let mut uses: HashMap<String, usize> = HashMap::new();
        for name in snippets.iter().filter_map(|(snippet, _)| keyword(snippet)) {
            *uses.entry(name).or_default() += 1;
        }
        Ok(snippets
            .into_iter()
            .map(|(snippet, folder)| Prompt {
                name: keyword(&snippet)
                    .filter(|name| uses[name] == 1)
                    .unwrap_or_else(|| title_name(&snippet)),
                description: match folder {
                    Some(folder) => format!("{} ({folder})", snippet.title),
                    None => snippet.title.clone(),
                },
                snippet,
            })
            .collect())
    }
}

/// Clients turn prompt names into slash commands, so keep only characters that all of them accept.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if out.len() == 40 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// The end of the ID keeps equal titles apart, and titles without any ASCII letters usable.
fn title_name(snippet: &Snippet) -> String {
    let title = slug(&snippet.title);
    let title = if title.is_empty() { "snippet" } else { &title };
    let id = snippet.id.to_string().to_lowercase();
    format!("{title}-{}", &id[id.len() - 6..])
}

/// `{{:default}}` has no name to pass a value by. It always takes its default.
fn placeholders(snippet: &Snippet) -> impl Iterator<Item = CustomPlaceholder> {
    extract_custom_placeholders(&snippet.body).into_iter().filter(|p| !p.name.is_empty())
}

fn is_required(placeholder: &CustomPlaceholder) -> bool {
    matches!(&placeholder.kind, PlaceholderKind::Text { default_value } if default_value.is_empty())
}

fn argument(placeholder: &CustomPlaceholder) -> Value {
    let mut argument = json!({ "name": placeholder.name, "required": is_required(placeholder) });
    match &placeholder.kind {
        PlaceholderKind::Text { default_value } if default_value.is_empty() => {}
        PlaceholderKind::Text { default_value } => argument["description"] = json!(format!("Default: {default_value}")),
        PlaceholderKind::Choice { options } => {
            argument["description"] = json!(format!("One of: {}. Default: {}", options.join(", "), options[0]));
        }
    }
    argument
}

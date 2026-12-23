//! A Shiki catalog and independently compressed TextMate registrations.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use miniz_oxide::inflate::decompress_to_vec_zlib;
use serde::Deserialize;

use crate::{Error, Language, Result};

#[derive(Deserialize)]
struct Catalog {
    grammars: Vec<BundledGrammar>,
    names: Vec<(String, usize)>,
}

#[derive(Deserialize)]
pub(crate) struct BundledGrammar {
    pub name: String,
    pub scope: String,
    pub inject_to: Vec<String>,
    start: usize,
    end: usize,
    dependencies: Vec<usize>,
    #[serde(skip)]
    language: OnceLock<std::result::Result<Language, String>>,
}

pub(crate) struct BundledGrammars {
    grammars: Vec<BundledGrammar>,
    names: HashMap<String, usize>,
    scopes: HashMap<String, usize>,
    data: &'static [u8],
}

impl BundledGrammars {
    pub fn new(bytes: &'static [u8]) -> Result<Self> {
        let (size, bytes) = bytes
            .split_first_chunk::<4>()
            .ok_or_else(|| invalid("missing catalog length"))?;
        let (catalog, data) = bytes
            .split_at_checked(u32::from_le_bytes(*size) as usize)
            .ok_or_else(|| invalid("truncated catalog"))?;
        let Catalog { grammars, names } = serde_json::from_slice(catalog)?;
        let mut unique_names = HashSet::new();
        let mut unique_scopes = HashSet::new();
        let mut end = 0;
        for grammar in &grammars {
            if grammar.start != end || grammar.end <= grammar.start || grammar.end > data.len() {
                return Err(invalid(format!("invalid offset for {}", grammar.name)));
            }
            if !unique_names.insert(grammar.name.as_str())
                || !unique_scopes.insert(grammar.scope.as_str())
                || grammar.dependencies.iter().any(|&id| id >= grammars.len())
            {
                return Err(invalid(format!(
                    "invalid catalog entry for {}",
                    grammar.name
                )));
            }
            end = grammar.end;
        }
        if end != data.len() {
            return Err(invalid("unexpected trailing data"));
        }
        let mut name_map = HashMap::new();
        for (name, id) in names {
            if id >= grammars.len() || name_map.insert(name, id).is_some() {
                return Err(invalid("invalid language name or alias"));
            }
        }
        for &id in name_map.values() {
            if name_map.get(&grammars[id].name) != Some(&id) {
                return Err(invalid(format!(
                    "missing canonical name {}",
                    grammars[id].name
                )));
            }
        }
        let scopes = grammars
            .iter()
            .enumerate()
            .map(|(id, grammar)| (grammar.scope.clone(), id))
            .collect();
        Ok(Self {
            grammars,
            names: name_map,
            scopes,
            data,
        })
    }

    pub fn grammar(&self, name: &str) -> Option<&BundledGrammar> {
        self.names.get(name).map(|&id| &self.grammars[id])
    }

    pub fn by_scope(&self, scope: &str) -> Option<&BundledGrammar> {
        self.scopes.get(scope).map(|&id| &self.grammars[id])
    }

    pub fn dependencies<'a>(
        &'a self,
        grammar: &'a BundledGrammar,
    ) -> impl Iterator<Item = &'a BundledGrammar> + 'a {
        grammar.dependencies.iter().map(|&id| &self.grammars[id])
    }

    pub fn language<'a>(&self, grammar: &'a BundledGrammar) -> Result<&'a Language> {
        grammar
            .language
            .get_or_init(|| {
                let json = decompress_to_vec_zlib(&self.data[grammar.start..grammar.end])
                    .map_err(|e| e.to_string())?;
                let json = std::str::from_utf8(&json).map_err(|e| e.to_string())?;
                let language = Language::from_json(json).map_err(|e| e.to_string())?;
                if language.name != grammar.name
                    || language.scope_name != grammar.scope
                    || language.inject_to != grammar.inject_to
                {
                    return Err("registration differs from catalog".into());
                }
                Ok(language)
            })
            .as_ref()
            .map_err(|message| invalid(format!("{}: {message}", grammar.name)))
    }

    /// The JSON of every grammar, for tests over all of them.
    #[cfg(test)]
    pub fn raw_json(&self) -> impl Iterator<Item = String> + '_ {
        self.grammars.iter().map(|grammar| {
            let json = decompress_to_vec_zlib(&self.data[grammar.start..grammar.end]).unwrap();
            String::from_utf8(json).unwrap()
        })
    }

    pub fn loaded_names(&self) -> impl Iterator<Item = &str> {
        self.grammars.iter().filter_map(|grammar| {
            matches!(grammar.language.get(), Some(Ok(_))).then_some(grammar.name.as_str())
        })
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid {
        kind: "grammar bundle",
        message: message.into(),
    }
}

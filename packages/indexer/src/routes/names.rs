//! Registered names at one indexed block (indexer.md section 2.23).

use std::collections::BTreeMap;
use std::sync::PoisonError;

use heartwood_crypto::transactions::types::Operation;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::request::Fields;
use super::search::{corrupt, read_at};
use super::{Answer, ApiError, Context, render, sharing, text};

#[derive(Debug)]
pub(crate) struct Record {
    holder: [u8; 32],
    registered: u32,
    validator: bool,
}

pub(crate) type Registry = BTreeMap<String, Record>;

// Only the two name operations need decoding. The index already resolves validator registrations
// that keep an existing name. Each arm walks its own index in chain order, including claims in the
// same block. No index rebuild or second source of truth is needed on upgrade.
fn advance(
    context: &Context,
    db: &Connection,
    names: &mut Registry,
    after: u32,
    end: u32,
) -> Result<(), ApiError> {
    let mut query = db.prepare(
        "SELECT height, position, address, name, NULL FROM validator_registrations
         WHERE height > ?1 AND height <= ?2
         UNION ALL
         SELECT o.height, o.position, o.address, NULL, t.bytes FROM operations o
         JOIN transactions t USING (height, position)
         WHERE o.type = 'NAME_REGISTER' AND o.height > ?1 AND o.height <= ?2
         UNION ALL
         SELECT o.height, o.position, o.address, NULL, t.bytes FROM operations o
         JOIN transactions t USING (height, position)
         WHERE o.type = 'NAME_CLAIM' AND o.height > ?1 AND o.height <= ?2
         ORDER BY 1, 2",
    )?;
    let mut rows = query.query([after, end])?;
    while let Some(row) = rows.next()? {
        let height = row.get(0)?;
        let holder = row.get(2)?;
        let validator: Option<String> = row.get(3)?;
        let (name, validator) = match validator {
            Some(name) => (name, true),
            None => {
                let tx = if context.reader.activation.is_some() {
                    crate::sealing::Body::read(db, height, &context.milestones)?
                        .row(row.get(1)?)?
                        .tx
                        .clone()
                } else {
                    render::decode(context, db, height, &row.get::<_, Vec<u8>>(4)?)?
                };
                match &tx.unsigned().operation {
                    Operation::NameRegister(name) => (name.clone(), false),
                    Operation::NameClaim(claim) => (claim.name.clone(), false),
                    _ => return Err(corrupt("a name operation")),
                }
            }
        };
        // The first registration fixes the height. A claim gives the name to the sender,
        // and once a validator holds a name it can never move.
        let record = names.entry(name).or_insert(Record {
            holder,
            registered: height,
            validator,
        });
        record.holder = holder;
        record.validator = validator;
    }
    Ok(())
}

/// `/name/list`. Keep one ordered registry per reader, independent of requested pages and prefixes.
pub fn list(context: &Context, fields: &Fields) -> Answer {
    let prefix = fields.text("prefix")?;
    if let Some(value) = prefix {
        text::parse_name(value, "prefix")?;
    }
    let prefix = prefix.unwrap_or_default();
    let page = fields.paging()?;
    context.read_tip(|db, tip| {
        let at = sharing::read_block(db, tip, fields)?;
        let reader = &context.reader;
        let mut cache = reader.names.lock().unwrap_or_else(PoisonError::into_inner);
        // Take the old map out before writing, so a failed or interrupted read can never publish
        // part of an update. A rewind or replacement invalidates it, even at the same height.
        let (after, mut names) = match cache.take() {
            Some((last, names)) if read_at(db, at, last.height)? == last => (last.height, names),
            _ => (0, Registry::new()),
        };
        if after < at.height {
            advance(context, db, &mut names, after, at.height)?;
        }
        let matching = names
            .range(prefix.to_owned()..)
            .take_while(|(name, _)| name.starts_with(prefix));
        let total = if prefix.is_empty() {
            names.len()
        } else {
            matching.clone().count()
        };
        let (first, last) = page.window(total);
        let list: Vec<_> = matching
            .take(last)
            .skip(first)
            .map(|(name, record)| {
                json!({
                    "name": name,
                    "holder": render::address(context, &record.holder),
                    "registration_height": record.registered,
                    "validator": record.validator,
                })
            })
            .collect();
        *cache = Some((at, names));
        let mut answer = render::stamp(context, at);
        page.finish(&mut answer, list.len(), total);
        answer.insert("names".into(), Value::Array(list));
        Ok(answer)
    })
}

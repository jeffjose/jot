//! Where a Google account's machines are: a record on the BitTorrent DHT
//! (and pkarr's relays), under a key made from the account's number, so
//! that a phone signed in as that account finds the same record.
//!
//! The record says, for each machine, its name and its iroh key: nothing
//! that lets anyone in (a machine still asks for the account's Google
//! token), so it is fine for it to be read. Anyone who knows the account's
//! number could also write it (its key is made from the number alone);
//! the most that does is keep a new phone from finding a machine, never
//! let it in to a wrong one: a machine that is not the account's cannot
//! show the account's token (gate.rs, dial.rs). Each machine writes it
//! again every half hour, keeping the others' entries.

use pkarr::dns::rdata::RData;
use pkarr::{Client, Keypair, SignedPacket};
use std::io;

/// Entries not written again for this long are dropped (a machine gone).
const STALE_S: u64 = 30 * 86_400;

/// The record's key, from the account's number.
fn keypair(sub: &str) -> Keypair {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(b"jot directory v1\0");
    h.update(sub.as_bytes());
    let seed: [u8; 32] = h.finalize().into();
    Keypair::from_secret_key(&seed)
}

/// One machine: its name, its key, when it last wrote itself (s).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub id: String,
    pub at: u64,
}

fn client() -> io::Result<Client> {
    let mut b = Client::builder();
    // pkarr's relays are asked over reqwest's own TLS, which on Android
    // asks the platform's verifier and panics without its Java side (the
    // app crashed on every start once signed in): the DHT alone there.
    if cfg!(target_os = "android") {
        b.no_relays();
    }
    b.build().map_err(|e| io::Error::other(format!("the DHT could not be reached: {e}")))
}

fn parse(text: &str) -> Option<Entry> {
    let mut it = text.split_whitespace();
    let (name, id, at) = (it.next()?, it.next()?, it.next()?.parse().ok()?);
    Some(Entry { name: name.to_string(), id: id.to_string(), at })
}

fn entries(p: &SignedPacket) -> Vec<Entry> {
    p.resource_records("_jot")
        .filter_map(|rr| match &rr.rdata {
            RData::TXT(t) => String::try_from(t.clone()).ok(),
            _ => None,
        })
        .filter_map(|t| parse(&t))
        .collect()
}

/// The account's machines, as last written.
pub async fn list(sub: &str) -> io::Result<Vec<Entry>> {
    let c = client()?;
    match c.resolve(&keypair(sub).public_key(), pkarr::ResolvePolicy::NetworkOnly).await {
        Ok(p) => Ok(entries(&p)),
        Err(e) if e.to_string().to_lowercase().contains("not found") => Ok(Vec::new()),
        Err(e) => Err(io::Error::other(format!("the DHT: {e}"))),
    }
}

/// This machine written in the account's record (`name` at `id`), the
/// others' entries kept.
pub async fn publish(sub: &str, name: &str, id: &str) -> io::Result<usize> {
    let kp = keypair(sub);
    let c = client()?;
    let now = super::now_s();
    let mut all = match c.resolve(&kp.public_key(), pkarr::ResolvePolicy::NetworkOnly).await {
        Ok(p) => entries(&p),
        Err(_) => Vec::new(),
    };
    all.retain(|e| e.name != name && e.id != id && e.at + STALE_S > now);
    all.push(Entry { name: name.to_string(), id: id.to_string(), at: now });
    let texts: Vec<String> = all.iter().map(|e| format!("{} {} {}", e.name, e.id, e.at)).collect();
    let mut b = SignedPacket::builder();
    for t in &texts {
        let name = "_jot".try_into().map_err(|e| io::Error::other(format!("{e}")))?;
        let txt = t.as_str().try_into().map_err(|e| io::Error::other(format!("{e}")))?;
        b = b.txt(name, txt, 1800);
    }
    let p = b.sign(&kp).map_err(|e| io::Error::other(format!("{e}")))?;
    c.publish(&p).await.map_err(|e| io::Error::other(format!("the DHT: {e}")))?;
    Ok(all.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_has_one_record_key_and_another_account_another() {
        assert_eq!(keypair("1098").public_key(), keypair("1098").public_key());
        assert_ne!(keypair("1098").public_key(), keypair("1099").public_key());
    }

    #[test]
    fn entries_read_back_as_written() {
        let kp = keypair("1");
        let p = SignedPacket::builder().txt("_jot".try_into().unwrap(), "woodwind abc123 1797000000".try_into().unwrap(), 60).txt("_jot".try_into().unwrap(), "skyfall def456 1797000001".try_into().unwrap(), 60).sign(&kp).unwrap();
        let mut e = entries(&p);
        e.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(e, vec![Entry { name: "skyfall".into(), id: "def456".into(), at: 1797000001 }, Entry { name: "woodwind".into(), id: "abc123".into(), at: 1797000000 }]);
    }
}

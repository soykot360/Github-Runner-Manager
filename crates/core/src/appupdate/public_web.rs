//! The same releases from GitHub's public pages, for when its API is used up.
//! A page that does not look as expected is refused; the signatures decide.
use super::release::{METADATA_LIMIT, Release, RemoteAsset, metadata, release_url};
use super::{COMMIT, DIGEST, REPOSITORY, REPOSITORY_URL, TAG, is_prerelease};
use crate::web::Web;
use anyhow::{Result, bail};
use html5gum::emitters::default::DefaultEmitter;
use html5gum::{Token, Tokenizer};
use std::collections::BTreeMap;

pub async fn index(web: &Web) -> Result<Vec<Release>> {
    releases(&metadata(web, &format!("{REPOSITORY_URL}/releases.atom"), METADATA_LIMIT).await?)
}

pub async fn load(web: &Web, mut item: Release) -> Result<Release> {
    if !TAG.is_match(&item.tag) {
        bail!("invalid public release version");
    }
    let page = metadata(web, &format!("{REPOSITORY_URL}/releases/tag/{}", item.tag), METADATA_LIMIT).await?;
    badge(&page, &mut item)?;
    if !item.immutable || item.prerelease != is_prerelease(&item.tag) {
        bail!("public release is not an immutable release on the expected channel");
    }
    item.public_web = true;
    let list = metadata(web, &format!("{REPOSITORY_URL}/releases/expanded_assets/{}", item.tag), METADATA_LIMIT).await?;
    item.assets = assets(&list, &item.tag)?;
    Ok(item)
}

/// A page as its tags and the text between them.
enum Part {
    Start(String, BTreeMap<String, String>),
    End(String),
    Text(String),
}

impl Part {
    fn is(&self, name: &str) -> bool {
        matches!(self, Part::Start(tag, _) if tag == name)
    }

    fn attribute(&self, name: &str) -> &str {
        match self {
            Part::Start(_, attributes) => attributes.get(name).map_or("", String::as_str),
            _ => "",
        }
    }

    fn has_class(&self, class: &str) -> bool {
        self.attribute("class").split_whitespace().any(|c| c == class)
    }

    fn says(&self, text: &str) -> bool {
        matches!(self, Part::Text(own) if own == text)
    }
}

fn parts(page: &[u8]) -> Vec<Part> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let mut emitter = DefaultEmitter::default();
    emitter.naively_switch_states(true); // scripts and styles are text
    let mut parts = Vec::new();
    for token in Tokenizer::new_with_emitter(page, emitter) {
        let Ok(token) = token;
        match token {
            Token::StartTag(tag) => parts.push(Part::Start(text(&tag.name), tag.attributes.iter().map(|(k, v)| (text(k), text(v))).collect())),
            Token::EndTag(tag) => parts.push(Part::End(text(&tag.name))),
            Token::String(words) => {
                let words = text(&words).trim().to_owned();
                if !words.is_empty() {
                    parts.push(Part::Text(words));
                }
            }
            _ => {}
        }
    }
    parts
}

fn releases(feed: &[u8]) -> Result<Vec<Release>> {
    let parts = parts(feed);
    if !parts.iter().any(|p| p.is("feed") && p.attribute("xmlns") == "http://www.w3.org/2005/Atom") {
        bail!("GitHub returned an unreadable public release feed");
    }
    let prefix = format!("{REPOSITORY_URL}/releases/tag/");
    let tags = parts.iter().filter(|p| p.is("link") && p.attribute("rel") == "alternate").filter_map(|p| p.attribute("href").strip_prefix(&prefix));
    Ok(tags.filter(|t| TAG.is_match(t)).map(|t| Release { tag: t.into(), prerelease: is_prerelease(t), public_web: true, ..Release::default() }).collect())
}

fn badge(page: &[u8], item: &mut Release) -> Result<()> {
    let parts = parts(page);
    // Release notes are editable and may contain anything that looks like a badge.
    let own = parts.iter().position(|p| p.has_class("markdown-body")).map_or(&parts[..], |notes| &parts[..notes]);
    let tree = format!("/{REPOSITORY}/tree/{}", item.tag);
    let list = format!("{REPOSITORY_URL}/releases/expanded_assets/{}", item.tag);
    if !own.iter().any(|p| p.is("a") && p.attribute("href") == tree) || !parts.iter().any(|p| p.is("include-fragment") && p.attribute("src") == list) {
        bail!("GitHub public release page does not identify the requested tag");
    }
    item.prerelease = own.windows(2).any(|w| w[0].is("span") && w[0].has_class("Label--warning") && w[1].says("Pre-release"));
    item.published = own.iter().find(|p| p.is("relative-time") && p.has_class("no-wrap")).and_then(|p| p.attribute("datetime").parse().ok());
    item.immutable = own.iter().enumerate().filter(|(_, p)| p.is("svg") && p.has_class("octicon-lock")).any(|(lock, _)| {
        let after = own[lock..].iter().position(|p| matches!(p, Part::End(tag) if tag == "svg")).map_or(own.len(), |end| lock + end + 1);
        matches!(&own[after..], [label, name, note, text, ..] if label.is("span") && name.says("Immutable")
            && note.has_class("sr-only") && text.says("release. Only release title and notes can be modified."))
    });
    Ok(())
}

fn assets(page: &[u8], tag: &str) -> Result<Vec<RemoteAsset>> {
    let prefix = format!("/{REPOSITORY}/releases/download/{tag}/");
    let mut assets: Vec<RemoteAsset> = Vec::new();
    for row in parts(page).split(|p| p.is("li") || matches!(p, Part::End(tag) if tag == "li")) {
        let mut names = row.iter().filter(|p| p.is("a")).filter_map(|p| {
            let link = p.attribute("href");
            link.strip_prefix(&prefix).filter(|name| !name.is_empty() && release_url(tag, name) == format!("https://github.com{link}"))
        });
        let mut digests = row.iter().filter(|p| p.is("clipboard-copy")).filter_map(|p| {
            let name = p.attribute("aria-label").strip_prefix("Copy to clipboard digest for ")?;
            let digest = p.attribute("value");
            digest.strip_prefix("sha256:").filter(|d| DIGEST.is_match(d)).map(|_| (name, digest))
        });
        let (name, digest) = (names.next(), digests.next());
        if names.next().is_some() {
            bail!("ambiguous public release download entry");
        }
        if digests.next().is_some() {
            bail!("ambiguous public release digest");
        }
        if let (Some(name), Some((named, digest))) = (name, digest)
            && name == named
        {
            if assets.iter().any(|a| a.name == name) {
                bail!("duplicate public release asset");
            }
            assets.push(RemoteAsset { name: name.into(), url: release_url(tag, name), size: 0, digest: digest.into() });
        }
    }
    if assets.is_empty() {
        bail!("GitHub did not report public asset digests");
    }
    Ok(assets)
}

pub async fn tagged_commit(web: &Web, tag: &str) -> Result<String> {
    advertised_commit(&metadata(web, &format!("{REPOSITORY_URL}.git/info/refs?service=git-upload-pack"), METADATA_LIMIT).await?, tag)
}

/// Reads what git's own protocol says about tag: it must be annotated.
fn advertised_commit(mut data: &[u8], tag: &str) -> Result<String> {
    let (target, peeled_target) = (format!("refs/tags/{tag}"), format!("refs/tags/{tag}^{{}}"));
    let (mut annotated, mut peeled, mut service) = (None, None, false);
    while data.len() >= 4 {
        let size = std::str::from_utf8(&data[..4]).ok().filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|s| usize::from_str_radix(s, 16).ok());
        let size = match size {
            Some(0) => {
                data = &data[4..];
                continue;
            }
            Some(size) if size >= 4 && size <= data.len() => size,
            _ => bail!("invalid Git tag advertisement"),
        };
        let line = String::from_utf8_lossy(&data[4..size]).trim().to_owned();
        data = &data[size..];
        if line == "# service=git-upload-pack" {
            service = true;
            continue;
        }
        let text = line.split('\0').next().unwrap_or_default();
        let Some((commit, name)) = text.split_once(' ').filter(|(commit, _)| COMMIT.is_match(commit)) else {
            continue;
        };
        if name == target && annotated.replace(commit.to_owned()).is_some() {
            bail!("duplicate public release tag");
        }
        if name == peeled_target && peeled.replace(commit.to_owned()).is_some() {
            bail!("duplicate peeled release tag");
        }
    }
    match (annotated, peeled) {
        (Some(annotated), Some(peeled)) if data.is_empty() && service && annotated != peeled => Ok(peeled),
        _ => bail!("release {tag} has no matching annotated tag"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG: &str = "v0.1.0-beta.2";

    #[test]
    fn a_release_needs_an_annotated_tag() {
        let commit = "a6c9db2c3628d1f9b9f0c188c1a3ab4302c15b34";
        let page = |peeled: &str| format!("001e# service=git-upload-pack\n0000004528d5a42190ddec4ee4b0cb08c808d0f6808afb4f refs/tags/{TAG}\n{peeled}0000");
        assert!(advertised_commit(page("").as_bytes(), TAG).is_err());
        assert_eq!(advertised_commit(page(&format!("0048{commit} refs/tags/{TAG}^{{}}\n")).as_bytes(), TAG).unwrap(), commit);
        for broken in ["", "0000", "+0ff", "ffff", "0001"] {
            assert!(advertised_commit(broken.as_bytes(), TAG).is_err(), "{broken}");
        }
    }

    #[test]
    fn a_badge_in_the_editable_notes_does_not_count() {
        let real = r#"<div><svg class="octicon octicon-lock"><path d="M4"></path></svg><span>
Immutable <span class="sr-only">release. Only release title and notes can be modified.</span></span></div>"#;
        for (content, want) in [(real.to_owned(), true), (format!(r#"<div class="markdown-body">{real}</div>"#), false), (format!("<script>{real}</script>"), false)] {
            let page = format!(
                r#"<a href="/{REPOSITORY}/tree/{TAG}">Tag</a><relative-time class="no-wrap" datetime="2026-12-25T11:52:43Z"></relative-time>
<span class="Label--warning">Pre-release</span>{content}<include-fragment src="{REPOSITORY_URL}/releases/expanded_assets/{TAG}"></include-fragment>"#
            );
            let mut item = Release { tag: TAG.into(), ..Release::default() };
            badge(page.as_bytes(), &mut item).unwrap();
            assert!(item.immutable == want && item.prerelease && item.published.is_some(), "{content}");
            assert!(badge(page.as_bytes(), &mut Release { tag: "v0.1.0".into(), ..Release::default() }).is_err());
        }
    }

    #[test]
    fn an_asset_needs_a_digest_with_its_own_name() {
        let digest = format!("sha256:{}", "d".repeat(64));
        let page = |named: &str| {
            format!(
                r#"<ul><li><a href="/{REPOSITORY}/releases/download/{TAG}/release-manifest.json">File</a>
<clipboard-copy aria-label="Copy to clipboard digest for {named}" value="{digest}"></clipboard-copy></li></ul>"#
            )
        };
        let good = page("release-manifest.json");
        let found = assets(good.as_bytes(), TAG).unwrap();
        assert!(found.len() == 1 && found[0].digest == digest);
        assert!(assets(page("wrong.json").as_bytes(), TAG).is_err());
        assert!(assets(format!("{good}{good}").as_bytes(), TAG).is_err(), "listed twice");
    }

    #[test]
    fn the_feed_lists_the_released_versions() {
        let feed = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><feed xmlns="http://www.w3.org/2005/Atom"><link rel="self" href="{REPOSITORY_URL}/releases/tag/v9.0.0"/>
<entry><link rel="alternate" type="text/html" href="{REPOSITORY_URL}/releases/tag/{TAG}"/><title>&lt;b&gt;</title></entry>
<entry><link rel="alternate" href="{REPOSITORY_URL}/releases/tag/nightly"/></entry></feed>"#
        );
        let found = releases(feed.as_bytes()).unwrap();
        assert!(found.len() == 1 && found[0].tag == TAG && found[0].prerelease && found[0].public_web);
        assert!(releases(b"<html></html>").is_err());
    }
}

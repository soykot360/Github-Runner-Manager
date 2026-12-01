package appupdate

import (
	"bytes"
	"context"
	"encoding/xml"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"golang.org/x/mod/semver"
	"golang.org/x/net/html"
)

const repositoryPath = "/" + Repository

func publicReleaseIndex(ctx context.Context, client *http.Client) ([]release, error) {
	payload, err := readMetadata(ctx, client, repositoryURL+"/releases.atom", metadataLimit)
	if err != nil {
		return nil, err
	}
	var feed struct {
		XMLName xml.Name `xml:"http://www.w3.org/2005/Atom feed"`
		Entries []struct {
			Time time.Time `xml:"updated"`
			Link []struct {
				Rel string `xml:"rel,attr"`
				URL string `xml:"href,attr"`
			} `xml:"link"`
		} `xml:"entry"`
	}
	if err := xml.Unmarshal(payload, &feed); err != nil {
		return nil, errors.New("GitHub returned an unreadable public release feed")
	}
	releases := make([]release, 0, len(feed.Entries))
	prefix := repositoryURL + "/releases/tag/"
	for _, entry := range feed.Entries {
		for _, link := range entry.Link {
			tag, ok := strings.CutPrefix(link.URL, prefix)
			if link.Rel == "alternate" && ok && tagPattern.MatchString(tag) {
				releases = append(releases, release{Tag: tag, Published: entry.Time, Prerelease: semver.Prerelease(tag) != "", publicWeb: true})
			}
		}
	}
	return releases, nil
}

func loadPublicRelease(ctx context.Context, client *http.Client, item release) (release, error) {
	if !tagPattern.MatchString(item.Tag) {
		return release{}, errors.New("invalid public release version")
	}
	page, err := readMetadata(ctx, client, repositoryURL+"/releases/tag/"+item.Tag, metadataLimit)
	if err != nil {
		return release{}, err
	}
	item.Immutable, item.Prerelease, item.Published, err = publicReleaseBadge(page, item.Tag)
	if err != nil {
		return release{}, err
	}
	if !item.Immutable || item.Prerelease != (semver.Prerelease(item.Tag) != "") {
		return release{}, errors.New("public release is not an immutable release on the expected channel")
	}
	item.publicWeb = true
	data, err := readMetadata(ctx, client, repositoryURL+"/releases/expanded_assets/"+item.Tag, metadataLimit)
	if err != nil {
		return release{}, err
	}
	item.Assets, err = publicReleaseAssets(data, item.Tag)
	return item, err
}

func attribute(n *html.Node, key string) string {
	for _, attr := range n.Attr {
		if attr.Key == key {
			return attr.Val
		}
	}
	return ""
}

func hasClass(n *html.Node, class string) bool {
	return slices.Contains(strings.Fields(attribute(n, "class")), class)
}

func textNodes(n *html.Node) string {
	if n.Type == html.TextNode {
		return n.Data
	}
	var text strings.Builder
	for child := range n.ChildNodes() {
		text.WriteString(textNodes(child))
	}
	return strings.TrimSpace(text.String())
}

func publicReleaseBadge(data []byte, tag string) (immutable, prerelease bool, published time.Time, err error) {
	doc, err := html.Parse(bytes.NewReader(data))
	if err != nil {
		return false, false, time.Time{}, err
	}
	var inRelease, inAssets bool
	for n := range doc.Descendants() {
		if n.Type != html.ElementNode {
			continue
		}
		if hasClass(n, "markdown-body") {
			break // Release notes are editable and may contain arbitrary rendered links.
		}
		if n.Data == "relative-time" && hasClass(n, "no-wrap") && published.IsZero() {
			published, _ = time.Parse(time.RFC3339, attribute(n, "datetime"))
		}
		if n.Data == "a" && attribute(n, "href") == repositoryPath+"/tree/"+tag {
			inRelease = true
		}
		if n.Data == "span" && hasClass(n, "Label--warning") && textNodes(n) == "Pre-release" {
			prerelease = true
		}
		if n.Data == "svg" && hasClass(n, "octicon-lock") && n.Parent != nil {
			for child := range n.Parent.ChildNodes() {
				if child.Type == html.ElementNode && child.Data == "span" && child.FirstChild != nil &&
					child.FirstChild.Type == html.TextNode && strings.TrimSpace(child.FirstChild.Data) == "Immutable" {
					for label := range child.ChildNodes() {
						if hasClass(label, "sr-only") && textNodes(label) == "release. Only release title and notes can be modified." {
							immutable = true
						}
					}
				}
			}
		}
	}
	for n := range doc.Descendants() {
		if n.Type == html.ElementNode && n.Data == "include-fragment" &&
			attribute(n, "src") == repositoryURL+"/releases/expanded_assets/"+tag {
			inAssets = true
		}
	}
	if !inRelease || !inAssets {
		return false, false, time.Time{}, errors.New("GitHub public release page does not identify the requested tag")
	}
	return immutable, prerelease, published, nil
}

func publicReleaseAssets(data []byte, tag string) ([]remoteAsset, error) {
	doc, err := html.Parse(bytes.NewReader(data))
	if err != nil {
		return nil, err
	}
	prefix := repositoryPath + "/releases/download/" + tag + "/"
	seen := make(map[string]bool)
	var assets []remoteAsset
	for row := range doc.Descendants() {
		if row.Type != html.ElementNode || row.Data != "li" {
			continue
		}
		var asset remoteAsset
		var digestName string
		for n := range row.Descendants() {
			if n.Type != html.ElementNode {
				continue
			}
			if n.Data == "a" {
				href := attribute(n, "href")
				name, ok := strings.CutPrefix(href, prefix)
				if ok && name != "" && releaseURL(tag, name) == "https://github.com"+href {
					if asset.Name != "" {
						return nil, errors.New("ambiguous public release download entry")
					}
					asset.Name, asset.URL = name, releaseURL(tag, name)
				}
			}
			if n.Data == "clipboard-copy" {
				name, ok := strings.CutPrefix(attribute(n, "aria-label"), "Copy to clipboard digest for ")
				value := attribute(n, "value")
				if ok && strings.HasPrefix(value, "sha256:") && sha256Pattern.MatchString(strings.TrimPrefix(value, "sha256:")) {
					if digestName != "" {
						return nil, errors.New("ambiguous public release digest")
					}
					digestName, asset.Digest = name, value
				}
			}
		}
		if asset.Name != "" && digestName == asset.Name {
			if seen[asset.Name] {
				return nil, errors.New("duplicate public release asset")
			}
			seen[asset.Name] = true
			assets = append(assets, asset)
		}
	}
	if len(assets) == 0 {
		return nil, errors.New("GitHub did not report public asset digests")
	}
	return assets, nil
}

func publicTaggedCommit(ctx context.Context, client *http.Client, tag string) (string, error) {
	data, err := readMetadata(ctx, client, repositoryURL+".git/info/refs?service=git-upload-pack", metadataLimit)
	if err != nil {
		return "", err
	}
	return advertisedTagCommit(data, tag)
}

func advertisedTagCommit(data []byte, tag string) (string, error) {
	const header = "# service=git-upload-pack\n"
	target := "refs/tags/" + tag
	var annotated, peeled string
	var service bool
	for len(data) >= 4 {
		size, err := strconv.ParseUint(string(data[:4]), 16, 16)
		if err != nil || size > uint64(len(data)) || size > 0 && size < 4 {
			return "", errors.New("invalid Git tag advertisement")
		}
		if size == 0 {
			data = data[4:]
			continue
		}
		line := strings.TrimSpace(string(data[4:size]))
		if line == strings.TrimSpace(header) {
			service = true
			data = data[size:]
			continue
		}
		data = data[size:]
		text, _, _ := strings.Cut(line, "\x00")
		sha, ref, ok := strings.Cut(text, " ")
		if !ok || !commitPattern.MatchString(sha) {
			continue
		}
		switch ref {
		case target:
			if annotated != "" {
				return "", errors.New("duplicate public release tag")
			}
			annotated = sha
		case target + "^{}":
			if peeled != "" {
				return "", errors.New("duplicate peeled release tag")
			}
			peeled = sha
		}
	}
	if len(data) != 0 || !service || annotated == "" || peeled == "" || annotated == peeled {
		return "", fmt.Errorf("release %s has no matching annotated tag", tag)
	}
	return peeled, nil
}

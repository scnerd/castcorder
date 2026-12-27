use crate::splice::Edits;
use crate::{SesxError, document, missing, named};
use editor_core::CutList;
use roxmltree::{Document, Node};
use uuid::Uuid;

/// Moves the session's own markers along with the cuts and adds new ones.
///
/// Markers live in an XMP packet, which is XML inside a CDATA section inside the session. Their
/// times count in the `frameRate` that their list declares.
pub(crate) fn rewrite(
    doc: &Document,
    rate: u32,
    cuts: &CutList,
    new: &[(i64, &str)],
    edits: &mut Edits,
) -> Result<(), SesxError> {
    let Some((start, packet)) = packet(doc)? else {
        return if new.is_empty() {
            Ok(())
        } else {
            Err(missing("place for markers"))
        };
    };
    let xmp = document(packet)?;
    if xmp.descendants().any(|n| {
        n.attributes()
            .any(|a| matches!(a.name(), "startTime" | "frameRate"))
    }) {
        return Err(SesxError::Markers);
    }
    let mut inner = Edits::default();
    // Where each marker's element starts, and its new time.
    let mut moved = Vec::new();
    for time in named(xmp.root(), "startTime") {
        moved.push(move_marker(time, rate, cuts, &mut inner)?);
    }
    if !new.is_empty() {
        add(&xmp, rate, new, &moved, &mut inner)?;
    }
    edits.replace(start..start + packet.len(), inner.apply(packet));
    Ok(())
}

/// The `.xmp` file that Audition keeps beside a FLAC, with markers added to it.
///
/// `known` is the one the recording has already, if any: its own markers and everything else in it
/// are kept, as long as it has a list for markers. Times are in samples from the start of the file.
pub fn mark_file(
    known: Option<&str>,
    rate: u32,
    markers: &[(i64, &str)],
) -> Result<String, SesxError> {
    let empty = format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\" \
         xmlns:xmpDM=\"http://ns.adobe.com/xmp/1.0/DynamicMedia/\">\n\
         <xmpDM:Tracks><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\n\
         <xmpDM:trackName>CuePoint Markers</xmpDM:trackName>\n\
         <xmpDM:trackType>Cue</xmpDM:trackType>\n\
         <xmpDM:frameRate>f{rate}</xmpDM:frameRate>\n\
         </rdf:li></rdf:Bag></xmpDM:Tracks>\n\
         </rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>"
    );
    let has_list = |text: &&str| {
        let xmp = document(text);
        xmp.is_ok_and(|x| named(x.root(), "trackType").any(|n| n.text() == Some("Cue")))
    };
    let text = known.filter(has_list).unwrap_or(&empty);
    let xmp = document(text)?;
    let times = named(xmp.root(), "startTime");
    let own = times.map(|time| {
        let marker = time.parent().ok_or(SesxError::Markers)?;
        Ok((marker.range().start, whole(time)?))
    });
    let own: Vec<(usize, i64)> = own.collect::<Result<_, SesxError>>()?;
    let mut edits = Edits::default();
    if !markers.is_empty() {
        add(&xmp, rate, markers, &own, &mut edits)?;
    }
    Ok(edits.apply(text))
}

/// The XMP packet and where it starts in the session's text.
fn packet<'a>(doc: &'a Document) -> Result<Option<(usize, &'a str)>, SesxError> {
    const OPEN: &str = "<![CDATA[";
    const CLOSE: &str = "]]>";
    let Some(node) = named(doc.root_element(), "xmpMetadata").next() else {
        return Ok(None);
    };
    let raw = &doc.input_text()[node.range()];
    let Some(open) = raw.find(OPEN) else {
        return Ok(None);
    };
    let from = open + OPEN.len();
    let to = raw.rfind(CLOSE).ok_or(SesxError::Markers)?;
    if raw[from..to].contains(CLOSE) {
        return Err(SesxError::Markers);
    }
    Ok(Some((node.range().start + from, &raw[from..to])))
}

fn move_marker(
    time: Node,
    rate: u32,
    cuts: &CutList,
    edits: &mut Edits,
) -> Result<(usize, i64), SesxError> {
    let list_rate = time
        .ancestors()
        .find_map(|n| n.children().find(|c| c.tag_name().name() == "frameRate"))
        .and_then(|n| declared_rate(n.text()?))
        .ok_or(SesxError::Markers)?;
    let to_session = |t: i64| rescale(t, list_rate, rate);
    let to_list = |t: i64| rescale(t, rate, list_rate);
    let start = whole(time)?;
    let moved = to_list(cuts.map(to_session(start)));
    set_text(time, moved, edits);
    let marker = time.parent().ok_or(SesxError::Markers)?;
    if let Some(node) = marker
        .children()
        .find(|c| c.tag_name().name() == "duration")
    {
        let end = to_list(cuts.map(to_session(start + whole(node)?)));
        set_text(node, end - moved, edits);
    }
    Ok((marker.range().start, moved))
}

fn add(
    xmp: &Document,
    rate: u32,
    new: &[(i64, &str)],
    moved: &[(usize, i64)],
    edits: &mut Edits,
) -> Result<(), SesxError> {
    let list = named(xmp.root(), "trackType")
        .find(|n| n.text() == Some("Cue"))
        .and_then(|n| n.parent())
        .ok_or_else(|| missing("place for markers"))?;
    let frame_rate = list
        .children()
        .find(|c| c.tag_name().name() == "frameRate")
        .ok_or(SesxError::Markers)?;
    let markers = list.children().find(|c| c.tag_name().name() == "markers");
    let existing = markers.and_then(|m| named(m, "Seq").next());
    let filled = existing.filter(|s| s.children().any(|c| c.is_element()));

    // An empty list may declare a rate that is not the session's. With no markers to keep in step
    // with, declare the session's own, so times read the same however Audition counts them.
    let list_rate = if filled.is_some() {
        frame_rate
            .text()
            .and_then(declared_rate)
            .ok_or(SesxError::Markers)?
    } else {
        set_text(frame_rate, format!("f{rate}"), edits);
        rate
    };
    // Audition keeps markers in time order.
    let mut new: Vec<(i64, &str)> = new
        .iter()
        .map(|(at, name)| (rescale(*at, rate, list_rate), *name))
        .collect();
    new.sort_by_key(|(at, _)| *at);
    let items = new
        .iter()
        .enumerate()
        .map(|(i, (at, name))| (*at, item(i, *at, name)));
    if let Some(filled) = filled {
        let own = filled.range();
        let last = filled.children().rfind(|c| c.is_element());
        let end = last.map_or(own.end, |n| n.range().end);
        // Markers that share a place are written as one edit, in order.
        let mut places: std::collections::BTreeMap<usize, String> = Default::default();
        for (at, item) in items {
            let next = moved
                .iter()
                .find(|(place, time)| own.contains(place) && *time > at);
            let place = next.map_or(end, |(place, _)| *place);
            places.entry(place).or_default().push_str(&item);
        }
        for (place, items) in places {
            edits.replace(place..place, items);
        }
    } else {
        let items: String = items.map(|(_, item)| item).collect();
        let block = format!("<xmpDM:markers><rdf:Seq>{items}\n</rdf:Seq></xmpDM:markers>");
        match markers {
            Some(empty) => edits.replace(empty.range(), block),
            None => {
                let end = frame_rate.range().end;
                edits.replace(end..end, format!("\n{block}"));
            }
        }
    }
    Ok(())
}

fn item(index: usize, at: i64, name: &str) -> String {
    let id = Uuid::new_v5(
        &Uuid::NAMESPACE_OID,
        format!("marker/{index}/{at}/{name}").as_bytes(),
    );
    // "]]>" would end the CDATA section the packet sits in; escaping ">" prevents it.
    let name = name
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "\n<rdf:li rdf:parseType=\"Resource\">\
         <xmpDM:startTime>{at}</xmpDM:startTime>\
         <xmpDM:name>{name}</xmpDM:name>\
         <xmpDM:cuePointParams><rdf:Seq><rdf:li rdf:parseType=\"Resource\">\
         <xmpDM:key>marker_guid</xmpDM:key><xmpDM:value>xmp:id:{id}</xmpDM:value>\
         </rdf:li></rdf:Seq></xmpDM:cuePointParams>\
         <xmpDM:guid>xmp:id:{id}</xmpDM:guid></rdf:li>"
    )
}

fn set_text(node: Node, value: impl ToString, edits: &mut Edits) {
    if let Some(text) = node.first_child() {
        edits.replace(text.range(), value.to_string());
    }
}

fn whole(node: Node) -> Result<i64, SesxError> {
    node.text()
        .and_then(|t| t.trim().parse().ok())
        .ok_or(SesxError::Markers)
}

/// "f48000" is 48000 units a second.
fn declared_rate(text: &str) -> Option<u32> {
    text.trim()
        .strip_prefix('f')?
        .parse()
        .ok()
        .filter(|r| *r > 0)
}

fn rescale(at: i64, from: u32, to: u32) -> i64 {
    let (from, to) = (i128::from(from), i128::from(to));
    ((i128::from(at) * to * 2 + from) / (from * 2)) as i64
}

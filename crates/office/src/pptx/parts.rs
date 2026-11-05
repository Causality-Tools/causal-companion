//! The fixed parts of a plain deck: a slide master, its two layouts (Title Slide, Title and Content),
//! a notes master, and a theme each. Plain on purpose: with no template, nothing is styled beyond
//! what reads cleanly.

use crate::docx::package::XML_DECL;

pub(crate) const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(crate) const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The namespaces every PresentationML part here declares.
pub(crate) fn ns() -> String {
    format!(r#"xmlns:a="{A}" xmlns:r="{R}" xmlns:p="{P}""#)
}

/// A shape tree's own group properties, which every tree starts with.
pub(crate) const TREE_START: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;

/// A placeholder shape with a position, as a master or layout holds it.
fn placeholder(id: u32, name: &str, ph: &str, (x, y, cx, cy): (u64, u64, u64, u64)) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-GB"/></a:p></p:txBody></p:sp>"#
    )
}

const TITLE_BOX: (u64, u64, u64, u64) = (838200, 365125, 10515600, 1325563);
const BODY_BOX: (u64, u64, u64, u64) = (838200, 1825625, 10515600, 4351338);

const CLR_MAP: &str = r#"bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink""#;

pub(crate) fn slide_master() -> String {
    format!(
        r#"{XML_DECL}<p:sldMaster {}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>{TREE_START}{}{}</p:spTree></p:cSld><p:clrMap {CLR_MAP}/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/><p:sldLayoutId id="2147483650" r:id="rId2"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle><a:lvl1pPr algn="l"><a:defRPr sz="4000" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mj-lt"/><a:ea typeface="+mj-ea"/><a:cs typeface="+mj-cs"/></a:defRPr></a:lvl1pPr></p:titleStyle><p:bodyStyle><a:lvl1pPr marL="228600" indent="-228600"><a:spcBef><a:spcPts val="1000"/></a:spcBef><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/><a:defRPr sz="2400" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/><a:cs typeface="+mn-cs"/></a:defRPr></a:lvl1pPr></p:bodyStyle><p:otherStyle><a:defPPr><a:defRPr lang="en-GB"/></a:defPPr></p:otherStyle></p:txStyles></p:sldMaster>"#,
        ns(),
        placeholder(
            2,
            "Title Placeholder 1",
            r#"<p:ph type="title"/>"#,
            TITLE_BOX
        ),
        placeholder(
            3,
            "Text Placeholder 2",
            r#"<p:ph type="body" idx="1"/>"#,
            BODY_BOX
        ),
    )
}

/// Layout 1, Title Slide; layout 2, Title and Content.
pub(crate) fn slide_layout(n: u8) -> String {
    let (ty, name, shapes) = if n == 1 {
        (
            "title",
            "Title Slide",
            format!(
                "{}{}",
                placeholder(
                    2,
                    "Title 1",
                    r#"<p:ph type="ctrTitle"/>"#,
                    (1524000, 1122363, 9144000, 2387600)
                ),
                placeholder(
                    3,
                    "Subtitle 2",
                    r#"<p:ph type="subTitle" idx="1"/>"#,
                    (1524000, 3602038, 9144000, 1655762)
                ),
            ),
        )
    } else {
        (
            "obj",
            "Title and Content",
            format!(
                "{}{}",
                placeholder(2, "Title 1", r#"<p:ph type="title"/>"#, TITLE_BOX),
                placeholder(3, "Content Placeholder 2", r#"<p:ph idx="1"/>"#, BODY_BOX),
            ),
        )
    };
    format!(
        r#"{XML_DECL}<p:sldLayout {} type="{ty}" preserve="1"><p:cSld name="{name}"><p:spTree>{TREE_START}{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#,
        ns()
    )
}

pub(crate) fn notes_master() -> String {
    format!(
        r#"{XML_DECL}<p:notesMaster {}><p:cSld><p:spTree>{TREE_START}{}</p:spTree></p:cSld><p:clrMap {CLR_MAP}/></p:notesMaster>"#,
        ns(),
        placeholder(
            2,
            "Notes Placeholder 1",
            r#"<p:ph type="body" idx="1"/>"#,
            (685800, 4400550, 5486400, 3600450)
        ),
    )
}

pub(crate) fn theme(name: &str) -> String {
    let accents = ["2563EB", "059669", "D97706", "DC2626", "7C3AED", "0891B2"];
    let accents: String = accents
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                r#"<a:accent{n}><a:srgbClr val="{c}"/></a:accent{n}>"#,
                n = i + 1
            )
        })
        .collect();
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#.repeat(3);
    let line =
        r#"<a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>"#.repeat(3);
    let effect = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    let font = r#"<a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/>"#;
    format!(
        r#"{XML_DECL}<a:theme xmlns:a="{A}" name="{name}"><a:themeElements><a:clrScheme name="{name}"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F2937"/></a:dk2><a:lt2><a:srgbClr val="F3F4F6"/></a:lt2>{accents}<a:hlink><a:srgbClr val="2563EB"/></a:hlink><a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink></a:clrScheme><a:fontScheme name="{name}"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="{name}"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{line}</a:lnStyleLst><a:effectStyleLst>{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"#
    )
}

pub(crate) fn pres_props() -> String {
    format!(r#"{XML_DECL}<p:presentationPr {}/>"#, ns())
}

pub(crate) fn view_props() -> String {
    format!(r#"{XML_DECL}<p:viewPr {}/>"#, ns())
}

pub(crate) fn table_styles() -> String {
    format!(
        r#"{XML_DECL}<a:tblStyleLst xmlns:a="{A}" def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"/>"#
    )
}

//! Atajos sobre `roxmltree`, sin espacios de nombres: en los documentos de oficina basta con el
//! nombre local.

use roxmltree::Node;

pub fn parse(text: &str) -> Option<roxmltree::Document<'_>> {
    let opt = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    roxmltree::Document::parse_with_options(text, opt).ok()
}

pub trait NodeExt<'a, 'i: 'a> {
    fn is(&self, name: &str) -> bool;
    fn child(&self, name: &str) -> Option<Node<'a, 'i>>;
    /// Hijo de hijo de…: `path("pPr/jc")`.
    fn path(&self, path: &str) -> Option<Node<'a, 'i>>;
    fn attr(&self, name: &str) -> Option<&'a str>;
    fn num(&self, name: &str) -> Option<f64>;
    fn kids(&self, name: &'static str) -> Vec<Node<'a, 'i>>;
    fn all(&self, name: &'static str) -> Vec<Node<'a, 'i>>;
    fn all_text(&self) -> String;
}

impl<'a, 'i: 'a> NodeExt<'a, 'i> for Node<'a, 'i> {
    fn is(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }

    fn child(&self, name: &str) -> Option<Node<'a, 'i>> {
        self.children().find(|c| c.is(name))
    }

    fn path(&self, path: &str) -> Option<Node<'a, 'i>> {
        path.split('/').try_fold(*self, |n, p| n.child(p))
    }

    fn attr(&self, name: &str) -> Option<&'a str> {
        self.attributes().find(|a| a.name() == name).map(|a| a.value())
    }

    fn num(&self, name: &str) -> Option<f64> {
        self.attr(name)?.trim().parse().ok()
    }

    fn kids(&self, name: &'static str) -> Vec<Node<'a, 'i>> {
        self.children().filter(|c| c.is(name)).collect()
    }

    fn all(&self, name: &'static str) -> Vec<Node<'a, 'i>> {
        self.descendants().filter(|c| c.is(name)).collect()
    }

    fn all_text(&self) -> String {
        self.descendants().filter_map(|n| n.is_text().then(|| n.text().unwrap_or(""))).collect()
    }
}

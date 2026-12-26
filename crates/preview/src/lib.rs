//! `preview_core`: lo que Vista Previa sabe hacer sin ventana (ADR 0007).
//!
//! - [`formats`]: qué archivos se abren y con qué lector.
//! - [`document`]: el modelo común. Todo son páginas: de un PDF, de una imagen, en blanco o una
//!   escena 3D. Por eso se pueden mezclar, girar, recortar y anotar igual.
//! - [`poppler`]: dibujo, texto, índice, enlaces y formularios de los PDF.
//! - [`pdf`]: escritura de PDF (páginas de varios orígenes, anotaciones, ocultaciones, cifrado).
//! - [`raster`]: imágenes: lectura, edición y escritura.
//! - [`annot`]: anotaciones y su dibujo.
//! - [`convert`]: textos y documentos de oficina, que se maquetan como PDF.
//! - [`model`]: modelos 3D y su dibujo.

pub mod annot;
pub mod convert;
pub mod document;
pub mod formats;
pub mod geom;
pub mod heif;
pub mod icc;
pub mod meta;
pub mod model;
pub mod ocr;
pub mod pdf;
pub mod poppler;
pub mod raster;
pub mod raw;
pub mod segment;
pub mod settings;
pub mod text;
pub mod xml;
pub mod zipread;

/// Error con un texto que se puede enseñar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// El documento está cifrado: hace falta contraseña (o la dada no sirve).
    Password,
    /// Formato que no se reconoce.
    Unsupported,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Password => f.write_str("password"),
            Self::Unsupported => f.write_str("unsupported"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    pub fn new(e: impl std::fmt::Display) -> Self {
        Self::Other(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

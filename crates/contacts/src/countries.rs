//! Países y orden de los campos de una dirección postal en cada uno.
//!
//! La tabla sale de los nombres de ICU (`es_MX` y `en`), ordenada por el nombre en español. El
//! nombre en español es también lo que se guarda en la configuración.

/// País: nombre en español (la clave que se guarda), nombre en inglés y orden de su dirección.
pub struct Country {
    pub es: &'static str,
    pub en: &'static str,
    pub layout: AddressLayout,
}

/// Campo de una dirección.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressPart {
    Street,
    PostalCode,
    City,
    State,
    Country,
}

/// Cómo se reparten los campos en líneas. Todos llevan los cinco campos: ningún dato se esconde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressLayout {
    /// Calle / C.P. Ciudad Estado / País (México, España, casi toda Europa y América Latina).
    PostalFirst,
    /// Calle / Ciudad Estado C.P. / País (Estados Unidos, Canadá, Australia).
    PostalLast,
    /// Cada dato en su línea, con el código postal al final (Reino Unido, Irlanda).
    Stacked,
    /// De lo grande a lo pequeño: C.P. / Estado Ciudad / Calle / País (Japón, China, Corea).
    LargeToSmall,
}

impl AddressLayout {
    pub const fn lines(self) -> &'static [&'static [AddressPart]] {
        use AddressPart::{City, Country, PostalCode, State, Street};
        match self {
            Self::PostalFirst => &[&[Street], &[PostalCode, City, State], &[Country]],
            Self::PostalLast => &[&[Street], &[City, State, PostalCode], &[Country]],
            Self::Stacked => &[&[Street], &[City], &[State], &[PostalCode], &[Country]],
            Self::LargeToSmall => &[&[PostalCode], &[State, City], &[Street], &[Country]],
        }
    }
}

/// El país con ese nombre, en español o en inglés, sin distinguir mayúsculas.
pub fn find(name: &str) -> Option<&'static Country> {
    let name = name.trim().to_lowercase();
    COUNTRIES.iter().find(|c| c.es.to_lowercase() == name || c.en.to_lowercase() == name)
}

/// Orden de los campos en `country`; el de México si no se reconoce.
pub fn layout_of(country: &str) -> AddressLayout {
    find(country).map_or(AddressLayout::PostalFirst, |c| c.layout)
}

const fn c(es: &'static str, en: &'static str, layout: AddressLayout) -> Country {
    Country { es, en, layout }
}

use AddressLayout::{LargeToSmall, PostalFirst, PostalLast, Stacked};

pub const COUNTRIES: &[Country] = &[
    c("Afganistán", "Afghanistan", PostalFirst),
    c("Albania", "Albania", PostalFirst),
    c("Alemania", "Germany", PostalFirst),
    c("Andorra", "Andorra", PostalFirst),
    c("Angola", "Angola", PostalFirst),
    c("Anguila", "Anguilla", PostalFirst),
    c("Antigua y Barbuda", "Antigua & Barbuda", PostalFirst),
    c("Arabia Saudita", "Saudi Arabia", PostalLast),
    c("Argelia", "Algeria", PostalFirst),
    c("Argentina", "Argentina", PostalFirst),
    c("Armenia", "Armenia", PostalFirst),
    c("Aruba", "Aruba", PostalFirst),
    c("Australia", "Australia", PostalLast),
    c("Austria", "Austria", PostalFirst),
    c("Azerbaiyán", "Azerbaijan", PostalFirst),
    c("Bahamas", "Bahamas", PostalFirst),
    c("Bangladés", "Bangladesh", PostalLast),
    c("Barbados", "Barbados", PostalFirst),
    c("Baréin", "Bahrain", PostalFirst),
    c("Bélgica", "Belgium", PostalFirst),
    c("Belice", "Belize", PostalFirst),
    c("Benín", "Benin", PostalFirst),
    c("Bermudas", "Bermuda", PostalFirst),
    c("Bielorrusia", "Belarus", PostalFirst),
    c("Bolivia", "Bolivia", PostalFirst),
    c("Bosnia y Herzegovina", "Bosnia & Herzegovina", PostalFirst),
    c("Botsuana", "Botswana", PostalFirst),
    c("Brasil", "Brazil", PostalFirst),
    c("Brunéi", "Brunei", PostalFirst),
    c("Bulgaria", "Bulgaria", PostalFirst),
    c("Burkina Faso", "Burkina Faso", PostalFirst),
    c("Burundi", "Burundi", PostalFirst),
    c("Bután", "Bhutan", PostalFirst),
    c("Cabo Verde", "Cape Verde", PostalFirst),
    c("Camboya", "Cambodia", PostalFirst),
    c("Camerún", "Cameroon", PostalFirst),
    c("Canadá", "Canada", PostalLast),
    c("Caribe neerlandés", "Caribbean Netherlands", PostalFirst),
    c("Catar", "Qatar", PostalFirst),
    c("Chad", "Chad", PostalFirst),
    c("Chequia", "Czechia", PostalFirst),
    c("Chile", "Chile", PostalFirst),
    c("China", "China", LargeToSmall),
    c("Chipre", "Cyprus", PostalFirst),
    c("Ciudad del Vaticano", "Vatican City", PostalFirst),
    c("Colombia", "Colombia", PostalFirst),
    c("Comoras", "Comoros", PostalFirst),
    c("Corea del Norte", "North Korea", LargeToSmall),
    c("Corea del Sur", "South Korea", LargeToSmall),
    c("Costa Rica", "Costa Rica", PostalFirst),
    c("Côte d’Ivoire", "Côte d’Ivoire", PostalFirst),
    c("Croacia", "Croatia", PostalFirst),
    c("Cuba", "Cuba", PostalFirst),
    c("Curazao", "Curaçao", PostalFirst),
    c("Dinamarca", "Denmark", PostalFirst),
    c("Dominica", "Dominica", PostalFirst),
    c("Ecuador", "Ecuador", PostalFirst),
    c("Egipto", "Egypt", PostalFirst),
    c("El Salvador", "El Salvador", PostalFirst),
    c("Emiratos Árabes Unidos", "United Arab Emirates", PostalFirst),
    c("Eritrea", "Eritrea", PostalFirst),
    c("Eslovaquia", "Slovakia", PostalFirst),
    c("Eslovenia", "Slovenia", PostalFirst),
    c("España", "Spain", PostalFirst),
    c("Estados Unidos", "United States", PostalLast),
    c("Estonia", "Estonia", PostalFirst),
    c("Eswatini", "Eswatini", PostalFirst),
    c("Etiopía", "Ethiopia", PostalFirst),
    c("Filipinas", "Philippines", PostalLast),
    c("Finlandia", "Finland", PostalFirst),
    c("Fiyi", "Fiji", PostalFirst),
    c("Francia", "France", PostalFirst),
    c("Gabón", "Gabon", PostalFirst),
    c("Gambia", "Gambia", PostalFirst),
    c("Georgia", "Georgia", PostalFirst),
    c("Ghana", "Ghana", PostalFirst),
    c("Gibraltar", "Gibraltar", Stacked),
    c("Granada", "Grenada", PostalFirst),
    c("Grecia", "Greece", PostalFirst),
    c("Groenlandia", "Greenland", PostalFirst),
    c("Guadalupe", "Guadeloupe", PostalFirst),
    c("Guam", "Guam", PostalLast),
    c("Guatemala", "Guatemala", PostalFirst),
    c("Guayana Francesa", "French Guiana", PostalFirst),
    c("Guernsey", "Guernsey", Stacked),
    c("Guinea", "Guinea", PostalFirst),
    c("Guinea Ecuatorial", "Equatorial Guinea", PostalFirst),
    c("Guinea-Bisáu", "Guinea-Bissau", PostalFirst),
    c("Guyana", "Guyana", PostalFirst),
    c("Haití", "Haiti", PostalFirst),
    c("Honduras", "Honduras", PostalFirst),
    c("Hong Kong", "Hong Kong", LargeToSmall),
    c("Hungría", "Hungary", PostalFirst),
    c("India", "India", PostalLast),
    c("Indonesia", "Indonesia", PostalLast),
    c("Irak", "Iraq", PostalFirst),
    c("Irán", "Iran", PostalFirst),
    c("Irlanda", "Ireland", Stacked),
    c("Isla de Man", "Isle of Man", Stacked),
    c("Isla de Navidad", "Christmas Island", PostalFirst),
    c("Isla Norfolk", "Norfolk Island", PostalFirst),
    c("Islandia", "Iceland", PostalFirst),
    c("Islas Åland", "Åland Islands", PostalFirst),
    c("Islas Caimán", "Cayman Islands", PostalFirst),
    c("Islas Cocos", "Cocos (Keeling) Islands", PostalFirst),
    c("Islas Cook", "Cook Islands", PostalFirst),
    c("Islas Feroe", "Faroe Islands", PostalFirst),
    c("Islas Malvinas", "Falkland Islands", Stacked),
    c("Islas Marianas del Norte", "Northern Mariana Islands", PostalLast),
    c("Islas Marshall", "Marshall Islands", PostalFirst),
    c("Islas Pitcairn", "Pitcairn Islands", PostalFirst),
    c("Islas Salomón", "Solomon Islands", PostalFirst),
    c("Islas Turcas y Caicos", "Turks & Caicos Islands", PostalFirst),
    c("Islas Vírgenes Británicas", "British Virgin Islands", PostalFirst),
    c("Islas Vírgenes de EE. UU.", "U.S. Virgin Islands", PostalLast),
    c("Israel", "Israel", PostalFirst),
    c("Italia", "Italy", PostalFirst),
    c("Jamaica", "Jamaica", PostalFirst),
    c("Japón", "Japan", LargeToSmall),
    c("Jersey", "Jersey", Stacked),
    c("Jordania", "Jordan", PostalFirst),
    c("Kazajistán", "Kazakhstan", PostalFirst),
    c("Kenia", "Kenya", Stacked),
    c("Kirguistán", "Kyrgyzstan", PostalFirst),
    c("Kiribati", "Kiribati", PostalFirst),
    c("Kuwait", "Kuwait", PostalFirst),
    c("Laos", "Laos", PostalFirst),
    c("Lesoto", "Lesotho", PostalFirst),
    c("Letonia", "Latvia", PostalFirst),
    c("Líbano", "Lebanon", PostalFirst),
    c("Liberia", "Liberia", PostalFirst),
    c("Libia", "Libya", PostalFirst),
    c("Liechtenstein", "Liechtenstein", PostalFirst),
    c("Lituania", "Lithuania", PostalFirst),
    c("Luxemburgo", "Luxembourg", PostalFirst),
    c("Macao", "Macao", LargeToSmall),
    c("Macedonia del Norte", "North Macedonia", PostalFirst),
    c("Madagascar", "Madagascar", PostalFirst),
    c("Malasia", "Malaysia", PostalFirst),
    c("Malaui", "Malawi", PostalFirst),
    c("Maldivas", "Maldives", PostalFirst),
    c("Mali", "Mali", PostalFirst),
    c("Malta", "Malta", PostalFirst),
    c("Marruecos", "Morocco", PostalFirst),
    c("Martinica", "Martinique", PostalFirst),
    c("Mauricio", "Mauritius", PostalFirst),
    c("Mauritania", "Mauritania", PostalFirst),
    c("Mayotte", "Mayotte", PostalFirst),
    c("México", "Mexico", PostalFirst),
    c("Micronesia", "Micronesia", PostalFirst),
    c("Moldavia", "Moldova", PostalFirst),
    c("Mónaco", "Monaco", PostalFirst),
    c("Mongolia", "Mongolia", PostalFirst),
    c("Montenegro", "Montenegro", PostalFirst),
    c("Montserrat", "Montserrat", PostalFirst),
    c("Mozambique", "Mozambique", PostalFirst),
    c("Myanmar", "Myanmar", PostalFirst),
    c("Namibia", "Namibia", PostalFirst),
    c("Nauru", "Nauru", PostalFirst),
    c("Nepal", "Nepal", PostalFirst),
    c("Nicaragua", "Nicaragua", PostalFirst),
    c("Níger", "Niger", PostalFirst),
    c("Nigeria", "Nigeria", PostalLast),
    c("Niue", "Niue", PostalFirst),
    c("Noruega", "Norway", PostalFirst),
    c("Nueva Caledonia", "New Caledonia", PostalFirst),
    c("Nueva Zelanda", "New Zealand", Stacked),
    c("Omán", "Oman", PostalFirst),
    c("Países Bajos", "Netherlands", PostalFirst),
    c("Pakistán", "Pakistan", PostalLast),
    c("Palaos", "Palau", PostalFirst),
    c("Panamá", "Panama", PostalFirst),
    c("Papúa Nueva Guinea", "Papua New Guinea", PostalFirst),
    c("Paraguay", "Paraguay", PostalFirst),
    c("Perú", "Peru", PostalFirst),
    c("Polinesia Francesa", "French Polynesia", PostalFirst),
    c("Polonia", "Poland", PostalFirst),
    c("Portugal", "Portugal", PostalFirst),
    c("Puerto Rico", "Puerto Rico", PostalLast),
    c("Reino Unido", "United Kingdom", Stacked),
    c("República Centroafricana", "Central African Republic", PostalFirst),
    c("República del Congo", "Congo - Brazzaville", PostalFirst),
    c("República Democrática del Congo", "Congo - Kinshasa", PostalFirst),
    c("República Dominicana", "Dominican Republic", PostalFirst),
    c("Reunión", "Réunion", PostalFirst),
    c("Ruanda", "Rwanda", PostalFirst),
    c("Rumania", "Romania", PostalFirst),
    c("Rusia", "Russia", PostalFirst),
    c("Sáhara Occidental", "Western Sahara", PostalFirst),
    c("Samoa", "Samoa", PostalFirst),
    c("Samoa Americana", "American Samoa", PostalLast),
    c("San Bartolomé", "St. Barthélemy", PostalFirst),
    c("San Cristóbal y Nieves", "St. Kitts & Nevis", PostalFirst),
    c("San Marino", "San Marino", PostalFirst),
    c("San Martín", "St. Martin", PostalFirst),
    c("San Pedro y Miquelón", "St. Pierre & Miquelon", PostalFirst),
    c("San Vicente y las Granadinas", "St. Vincent & Grenadines", PostalFirst),
    c("Santa Elena", "St. Helena", PostalFirst),
    c("Santa Lucía", "St. Lucia", PostalFirst),
    c("Santo Tomé y Príncipe", "São Tomé & Príncipe", PostalFirst),
    c("Senegal", "Senegal", PostalFirst),
    c("Serbia", "Serbia", PostalFirst),
    c("Seychelles", "Seychelles", PostalFirst),
    c("Sierra Leona", "Sierra Leone", PostalFirst),
    c("Singapur", "Singapore", PostalFirst),
    c("Sint Maarten", "Sint Maarten", PostalFirst),
    c("Siria", "Syria", PostalFirst),
    c("Somalia", "Somalia", PostalFirst),
    c("Sri Lanka", "Sri Lanka", Stacked),
    c("Sudáfrica", "South Africa", Stacked),
    c("Sudán", "Sudan", PostalFirst),
    c("Sudán del Sur", "South Sudan", PostalFirst),
    c("Suecia", "Sweden", PostalFirst),
    c("Suiza", "Switzerland", PostalFirst),
    c("Surinam", "Suriname", PostalFirst),
    c("Svalbard y Jan Mayen", "Svalbard & Jan Mayen", PostalFirst),
    c("Tailandia", "Thailand", PostalLast),
    c("Taiwán", "Taiwan", LargeToSmall),
    c("Tanzania", "Tanzania", PostalFirst),
    c("Tayikistán", "Tajikistan", PostalFirst),
    c("Territorios Palestinos", "Palestinian Territories", PostalFirst),
    c("Timor Oriental", "Timor-Leste", PostalFirst),
    c("Togo", "Togo", PostalFirst),
    c("Tokelau", "Tokelau", PostalFirst),
    c("Tonga", "Tonga", PostalFirst),
    c("Trinidad y Tobago", "Trinidad & Tobago", PostalFirst),
    c("Túnez", "Tunisia", PostalFirst),
    c("Turkmenistán", "Turkmenistan", PostalFirst),
    c("Turquía", "Türkiye", PostalFirst),
    c("Tuvalu", "Tuvalu", PostalFirst),
    c("Ucrania", "Ukraine", PostalFirst),
    c("Uganda", "Uganda", PostalFirst),
    c("Uruguay", "Uruguay", PostalFirst),
    c("Uzbekistán", "Uzbekistan", PostalFirst),
    c("Vanuatu", "Vanuatu", PostalFirst),
    c("Venezuela", "Venezuela", PostalFirst),
    c("Vietnam", "Vietnam", PostalFirst),
    c("Wallis y Futuna", "Wallis & Futuna", PostalFirst),
    c("Yemen", "Yemen", PostalFirst),
    c("Yibuti", "Djibouti", PostalFirst),
    c("Zambia", "Zambia", PostalFirst),
    c("Zimbabue", "Zimbabwe", PostalFirst),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_names_are_still_known() {
        // Los que ofrecía la lista anterior, que pueden estar guardados.
        for name in [
            "México", "España", "Estados Unidos", "Argentina", "Chile", "Colombia", "Perú",
            "Uruguay", "Canadá", "Reino Unido", "Francia", "Alemania",
        ] {
            assert!(COUNTRIES.iter().any(|c| c.es == name), "{name}");
        }
    }

    #[test]
    fn every_layout_has_every_part_once() {
        for layout in [PostalFirst, PostalLast, Stacked, LargeToSmall] {
            let parts: Vec<_> = layout.lines().iter().flat_map(|l| l.iter()).collect();
            assert_eq!(parts.len(), 5);
            for part in [
                AddressPart::Street, AddressPart::PostalCode, AddressPart::City,
                AddressPart::State, AddressPart::Country,
            ] {
                assert!(parts.contains(&&part));
            }
        }
    }

    #[test]
    fn an_address_follows_its_country_then_its_template_row() {
        use crate::model::{ContactsSettings, FieldKind};
        let mut s = ContactsSettings::default();
        let row = s.template_fields.iter().position(|k| *k == FieldKind::Address).unwrap();
        assert_eq!(s.address_layout(0, ""), PostalFirst);
        s.set_template_country_at(row, "Japón".into());
        assert_eq!(s.address_layout(0, ""), LargeToSmall);
        assert_eq!(s.address_layout(0, "Reino Unido"), Stacked);
        // Una segunda dirección, sin fila en la plantilla, usa el formato general.
        assert_eq!(s.address_layout(1, ""), PostalFirst);
        // Quitar otra fila no mueve el formato a la que no es.
        s.remove_template_field_at(0);
        assert_eq!(s.template_country_at(row - 1), "Japón");
    }

    #[test]
    fn finds_by_either_language() {
        assert_eq!(layout_of("united states"), PostalLast);
        assert_eq!(layout_of("Japón"), LargeToSmall);
        assert_eq!(layout_of("Narnia"), PostalFirst);
    }
}

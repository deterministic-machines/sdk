use std::fmt;

use serde::{Deserialize, Serialize};

/// The one product a sandbox belongs to, from when it's made. Its branches and
/// its next boots belong to the same one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum Product {
    #[default]
    Rle,
    Computer,
    /// Only `POST /api/builds` makes these.
    Build,
    /// Only a GitHub Actions job makes these.
    Ci,
}

impl Product {
    pub fn name(self) -> &'static str {
        match self {
            Self::Rle => "rle",
            Self::Computer => "computer",
            Self::Build => "build",
            Self::Ci => "ci",
        }
    }
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl TryFrom<String> for Product {
    type Error = String;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        [Self::Rle, Self::Computer, Self::Build, Self::Ci]
            .into_iter()
            .find(|product| product.name() == name)
            .ok_or_else(|| format!("{name:?} isn't a product"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_product_is_read_by_the_name_its_json_has() {
        for product in [Product::Rle, Product::Computer, Product::Build, Product::Ci] {
            assert_eq!(serde_json::to_value(product).unwrap(), product.name());
            assert_eq!(Product::try_from(product.name().to_owned()), Ok(product));
        }
        assert!(Product::try_from("sandbox".to_owned()).is_err());
    }
}

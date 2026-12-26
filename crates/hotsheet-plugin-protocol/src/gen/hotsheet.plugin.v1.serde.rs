impl serde::Serialize for AiDriveClaudeCategories {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.uncached_input != 0 {
            len += 1;
        }
        if self.cache_read != 0 {
            len += 1;
        }
        if self.cache_write_5m != 0 {
            len += 1;
        }
        if self.cache_write_1h != 0 {
            len += 1;
        }
        if self.cache_write_unclassified != 0 {
            len += 1;
        }
        if self.output != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveClaudeCategories", len)?;
        if self.uncached_input != 0 {
            struct_ser.serialize_field("uncachedInput", ToString::to_string(&self.uncached_input).as_str())?;
        }
        if self.cache_read != 0 {
            struct_ser.serialize_field("cacheRead", ToString::to_string(&self.cache_read).as_str())?;
        }
        if self.cache_write_5m != 0 {
            struct_ser.serialize_field("cacheWrite5m", ToString::to_string(&self.cache_write_5m).as_str())?;
        }
        if self.cache_write_1h != 0 {
            struct_ser.serialize_field("cacheWrite1h", ToString::to_string(&self.cache_write_1h).as_str())?;
        }
        if self.cache_write_unclassified != 0 {
            struct_ser.serialize_field("cacheWriteUnclassified", ToString::to_string(&self.cache_write_unclassified).as_str())?;
        }
        if self.output != 0 {
            struct_ser.serialize_field("output", ToString::to_string(&self.output).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveClaudeCategories {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "uncached_input",
            "uncachedInput",
            "cache_read",
            "cacheRead",
            "cache_write_5m",
            "cacheWrite5m",
            "cache_write_1h",
            "cacheWrite1h",
            "cache_write_unclassified",
            "cacheWriteUnclassified",
            "output",
        ];

        enum GeneratedField {
            UncachedInput,
            CacheRead,
            CacheWrite5m,
            CacheWrite1h,
            CacheWriteUnclassified,
            Output,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "uncachedInput" | "uncached_input" => Ok(GeneratedField::UncachedInput),
                            "cacheRead" | "cache_read" => Ok(GeneratedField::CacheRead),
                            "cacheWrite5m" | "cache_write_5m" => Ok(GeneratedField::CacheWrite5m),
                            "cacheWrite1h" | "cache_write_1h" => Ok(GeneratedField::CacheWrite1h),
                            "cacheWriteUnclassified" | "cache_write_unclassified" => Ok(GeneratedField::CacheWriteUnclassified),
                            "output" => Ok(GeneratedField::Output),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveClaudeCategories;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveClaudeCategories")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveClaudeCategories, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut uncached_input__ = None;
                let mut cache_read__ = None;
                let mut cache_write_5m__ = None;
                let mut cache_write_1h__ = None;
                let mut cache_write_unclassified__ = None;
                let mut output__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::UncachedInput => {
                            if uncached_input__.is_some() {
                                return Err(serde::de::Error::duplicate_field("uncachedInput"));
                            }
                            uncached_input__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheRead => {
                            if cache_read__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheRead"));
                            }
                            cache_read__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheWrite5m => {
                            if cache_write_5m__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheWrite5m"));
                            }
                            cache_write_5m__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheWrite1h => {
                            if cache_write_1h__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheWrite1h"));
                            }
                            cache_write_1h__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheWriteUnclassified => {
                            if cache_write_unclassified__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheWriteUnclassified"));
                            }
                            cache_write_unclassified__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Output => {
                            if output__.is_some() {
                                return Err(serde::de::Error::duplicate_field("output"));
                            }
                            output__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveClaudeCategories {
                    uncached_input: uncached_input__.unwrap_or_default(),
                    cache_read: cache_read__.unwrap_or_default(),
                    cache_write_5m: cache_write_5m__.unwrap_or_default(),
                    cache_write_1h: cache_write_1h__.unwrap_or_default(),
                    cache_write_unclassified: cache_write_unclassified__.unwrap_or_default(),
                    output: output__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveClaudeCategories", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveClaudeMessage {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.message_id.is_empty() {
            len += 1;
        }
        if !self.timestamp.is_empty() {
            len += 1;
        }
        if self.model.is_some() {
            len += 1;
        }
        if self.tokens_in != 0 {
            len += 1;
        }
        if self.tokens_out != 0 {
            len += 1;
        }
        if self.cache_read_in != 0 {
            len += 1;
        }
        if self.pricing.is_some() {
            len += 1;
        }
        if self.categories.is_some() {
            len += 1;
        }
        if self.complete {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveClaudeMessage", len)?;
        if !self.message_id.is_empty() {
            struct_ser.serialize_field("messageId", &self.message_id)?;
        }
        if !self.timestamp.is_empty() {
            struct_ser.serialize_field("timestamp", &self.timestamp)?;
        }
        if let Some(v) = self.model.as_ref() {
            struct_ser.serialize_field("model", v)?;
        }
        if self.tokens_in != 0 {
            struct_ser.serialize_field("tokensIn", ToString::to_string(&self.tokens_in).as_str())?;
        }
        if self.tokens_out != 0 {
            struct_ser.serialize_field("tokensOut", ToString::to_string(&self.tokens_out).as_str())?;
        }
        if self.cache_read_in != 0 {
            struct_ser.serialize_field("cacheReadIn", ToString::to_string(&self.cache_read_in).as_str())?;
        }
        if let Some(v) = self.pricing.as_ref() {
            struct_ser.serialize_field("pricing", v)?;
        }
        if let Some(v) = self.categories.as_ref() {
            struct_ser.serialize_field("categories", v)?;
        }
        if self.complete {
            struct_ser.serialize_field("complete", &self.complete)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveClaudeMessage {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "message_id",
            "messageId",
            "timestamp",
            "model",
            "tokens_in",
            "tokensIn",
            "tokens_out",
            "tokensOut",
            "cache_read_in",
            "cacheReadIn",
            "pricing",
            "categories",
            "complete",
        ];

        enum GeneratedField {
            MessageId,
            Timestamp,
            Model,
            TokensIn,
            TokensOut,
            CacheReadIn,
            Pricing,
            Categories,
            Complete,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "messageId" | "message_id" => Ok(GeneratedField::MessageId),
                            "timestamp" => Ok(GeneratedField::Timestamp),
                            "model" => Ok(GeneratedField::Model),
                            "tokensIn" | "tokens_in" => Ok(GeneratedField::TokensIn),
                            "tokensOut" | "tokens_out" => Ok(GeneratedField::TokensOut),
                            "cacheReadIn" | "cache_read_in" => Ok(GeneratedField::CacheReadIn),
                            "pricing" => Ok(GeneratedField::Pricing),
                            "categories" => Ok(GeneratedField::Categories),
                            "complete" => Ok(GeneratedField::Complete),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveClaudeMessage;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveClaudeMessage")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveClaudeMessage, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut message_id__ = None;
                let mut timestamp__ = None;
                let mut model__ = None;
                let mut tokens_in__ = None;
                let mut tokens_out__ = None;
                let mut cache_read_in__ = None;
                let mut pricing__ = None;
                let mut categories__ = None;
                let mut complete__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::MessageId => {
                            if message_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("messageId"));
                            }
                            message_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Timestamp => {
                            if timestamp__.is_some() {
                                return Err(serde::de::Error::duplicate_field("timestamp"));
                            }
                            timestamp__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Model => {
                            if model__.is_some() {
                                return Err(serde::de::Error::duplicate_field("model"));
                            }
                            model__ = map_.next_value()?;
                        }
                        GeneratedField::TokensIn => {
                            if tokens_in__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokensIn"));
                            }
                            tokens_in__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::TokensOut => {
                            if tokens_out__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokensOut"));
                            }
                            tokens_out__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheReadIn => {
                            if cache_read_in__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheReadIn"));
                            }
                            cache_read_in__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Pricing => {
                            if pricing__.is_some() {
                                return Err(serde::de::Error::duplicate_field("pricing"));
                            }
                            pricing__ = map_.next_value()?;
                        }
                        GeneratedField::Categories => {
                            if categories__.is_some() {
                                return Err(serde::de::Error::duplicate_field("categories"));
                            }
                            categories__ = map_.next_value()?;
                        }
                        GeneratedField::Complete => {
                            if complete__.is_some() {
                                return Err(serde::de::Error::duplicate_field("complete"));
                            }
                            complete__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveClaudeMessage {
                    message_id: message_id__.unwrap_or_default(),
                    timestamp: timestamp__.unwrap_or_default(),
                    model: model__,
                    tokens_in: tokens_in__.unwrap_or_default(),
                    tokens_out: tokens_out__.unwrap_or_default(),
                    cache_read_in: cache_read_in__.unwrap_or_default(),
                    pricing: pricing__,
                    categories: categories__,
                    complete: complete__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveClaudeMessage", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveClaudePricing {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.input != 0 {
            len += 1;
        }
        if self.cache_read != 0 {
            len += 1;
        }
        if self.cache_write_5m != 0 {
            len += 1;
        }
        if self.cache_write_1h != 0 {
            len += 1;
        }
        if self.cache_creation != 0 {
            len += 1;
        }
        if self.output != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveClaudePricing", len)?;
        if self.input != 0 {
            struct_ser.serialize_field("input", ToString::to_string(&self.input).as_str())?;
        }
        if self.cache_read != 0 {
            struct_ser.serialize_field("cacheRead", ToString::to_string(&self.cache_read).as_str())?;
        }
        if self.cache_write_5m != 0 {
            struct_ser.serialize_field("cacheWrite5m", ToString::to_string(&self.cache_write_5m).as_str())?;
        }
        if self.cache_write_1h != 0 {
            struct_ser.serialize_field("cacheWrite1h", ToString::to_string(&self.cache_write_1h).as_str())?;
        }
        if self.cache_creation != 0 {
            struct_ser.serialize_field("cacheCreation", ToString::to_string(&self.cache_creation).as_str())?;
        }
        if self.output != 0 {
            struct_ser.serialize_field("output", ToString::to_string(&self.output).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveClaudePricing {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "input",
            "cache_read",
            "cacheRead",
            "cache_write_5m",
            "cacheWrite5m",
            "cache_write_1h",
            "cacheWrite1h",
            "cache_creation",
            "cacheCreation",
            "output",
        ];

        enum GeneratedField {
            Input,
            CacheRead,
            CacheWrite5m,
            CacheWrite1h,
            CacheCreation,
            Output,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "input" => Ok(GeneratedField::Input),
                            "cacheRead" | "cache_read" => Ok(GeneratedField::CacheRead),
                            "cacheWrite5m" | "cache_write_5m" => Ok(GeneratedField::CacheWrite5m),
                            "cacheWrite1h" | "cache_write_1h" => Ok(GeneratedField::CacheWrite1h),
                            "cacheCreation" | "cache_creation" => Ok(GeneratedField::CacheCreation),
                            "output" => Ok(GeneratedField::Output),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveClaudePricing;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveClaudePricing")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveClaudePricing, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut input__ = None;
                let mut cache_read__ = None;
                let mut cache_write_5m__ = None;
                let mut cache_write_1h__ = None;
                let mut cache_creation__ = None;
                let mut output__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Input => {
                            if input__.is_some() {
                                return Err(serde::de::Error::duplicate_field("input"));
                            }
                            input__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheRead => {
                            if cache_read__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheRead"));
                            }
                            cache_read__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheWrite5m => {
                            if cache_write_5m__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheWrite5m"));
                            }
                            cache_write_5m__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheWrite1h => {
                            if cache_write_1h__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheWrite1h"));
                            }
                            cache_write_1h__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheCreation => {
                            if cache_creation__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheCreation"));
                            }
                            cache_creation__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Output => {
                            if output__.is_some() {
                                return Err(serde::de::Error::duplicate_field("output"));
                            }
                            output__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveClaudePricing {
                    input: input__.unwrap_or_default(),
                    cache_read: cache_read__.unwrap_or_default(),
                    cache_write_5m: cache_write_5m__.unwrap_or_default(),
                    cache_write_1h: cache_write_1h__.unwrap_or_default(),
                    cache_creation: cache_creation__.unwrap_or_default(),
                    output: output__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveClaudePricing", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveClaudeUserRow {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.interrupt {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveClaudeUserRow", len)?;
        if self.interrupt {
            struct_ser.serialize_field("interrupt", &self.interrupt)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveClaudeUserRow {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "interrupt",
        ];

        enum GeneratedField {
            Interrupt,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "interrupt" => Ok(GeneratedField::Interrupt),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveClaudeUserRow;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveClaudeUserRow")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveClaudeUserRow, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut interrupt__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Interrupt => {
                            if interrupt__.is_some() {
                                return Err(serde::de::Error::duplicate_field("interrupt"));
                            }
                            interrupt__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveClaudeUserRow {
                    interrupt: interrupt__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveClaudeUserRow", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveConversationContext {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.used_tokens.is_some() {
            len += 1;
        }
        if self.context_window_tokens.is_some() {
            len += 1;
        }
        if self.total_input_tokens.is_some() {
            len += 1;
        }
        if self.total_output_tokens.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveConversationContext", len)?;
        if let Some(v) = self.used_tokens.as_ref() {
            struct_ser.serialize_field("usedTokens", ToString::to_string(&v).as_str())?;
        }
        if let Some(v) = self.context_window_tokens.as_ref() {
            struct_ser.serialize_field("contextWindowTokens", ToString::to_string(&v).as_str())?;
        }
        if let Some(v) = self.total_input_tokens.as_ref() {
            struct_ser.serialize_field("totalInputTokens", ToString::to_string(&v).as_str())?;
        }
        if let Some(v) = self.total_output_tokens.as_ref() {
            struct_ser.serialize_field("totalOutputTokens", ToString::to_string(&v).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveConversationContext {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "used_tokens",
            "usedTokens",
            "context_window_tokens",
            "contextWindowTokens",
            "total_input_tokens",
            "totalInputTokens",
            "total_output_tokens",
            "totalOutputTokens",
        ];

        enum GeneratedField {
            UsedTokens,
            ContextWindowTokens,
            TotalInputTokens,
            TotalOutputTokens,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "usedTokens" | "used_tokens" => Ok(GeneratedField::UsedTokens),
                            "contextWindowTokens" | "context_window_tokens" => Ok(GeneratedField::ContextWindowTokens),
                            "totalInputTokens" | "total_input_tokens" => Ok(GeneratedField::TotalInputTokens),
                            "totalOutputTokens" | "total_output_tokens" => Ok(GeneratedField::TotalOutputTokens),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveConversationContext;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveConversationContext")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveConversationContext, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut used_tokens__ = None;
                let mut context_window_tokens__ = None;
                let mut total_input_tokens__ = None;
                let mut total_output_tokens__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::UsedTokens => {
                            if used_tokens__.is_some() {
                                return Err(serde::de::Error::duplicate_field("usedTokens"));
                            }
                            used_tokens__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::ContextWindowTokens => {
                            if context_window_tokens__.is_some() {
                                return Err(serde::de::Error::duplicate_field("contextWindowTokens"));
                            }
                            context_window_tokens__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::TotalInputTokens => {
                            if total_input_tokens__.is_some() {
                                return Err(serde::de::Error::duplicate_field("totalInputTokens"));
                            }
                            total_input_tokens__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::TotalOutputTokens => {
                            if total_output_tokens__.is_some() {
                                return Err(serde::de::Error::duplicate_field("totalOutputTokens"));
                            }
                            total_output_tokens__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveConversationContext {
                    used_tokens: used_tokens__,
                    context_window_tokens: context_window_tokens__,
                    total_input_tokens: total_input_tokens__,
                    total_output_tokens: total_output_tokens__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveConversationContext", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveDeclaration {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.tool_id.is_empty() {
            len += 1;
        }
        if !self.transport.is_empty() {
            len += 1;
        }
        if !self.program.is_empty() {
            len += 1;
        }
        if !self.args.is_empty() {
            len += 1;
        }
        if !self.content.is_empty() {
            len += 1;
        }
        if self.interrupt {
            len += 1;
        }
        if self.resume_flag.is_some() {
            len += 1;
        }
        if self.error_line.is_some() {
            len += 1;
        }
        if self.model_flag.is_some() {
            len += 1;
        }
        if self.effort_flag.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveDeclaration", len)?;
        if !self.tool_id.is_empty() {
            struct_ser.serialize_field("toolId", &self.tool_id)?;
        }
        if !self.transport.is_empty() {
            struct_ser.serialize_field("transport", &self.transport)?;
        }
        if !self.program.is_empty() {
            struct_ser.serialize_field("program", &self.program)?;
        }
        if !self.args.is_empty() {
            struct_ser.serialize_field("args", &self.args)?;
        }
        if !self.content.is_empty() {
            struct_ser.serialize_field("content", &self.content)?;
        }
        if self.interrupt {
            struct_ser.serialize_field("interrupt", &self.interrupt)?;
        }
        if let Some(v) = self.resume_flag.as_ref() {
            struct_ser.serialize_field("resumeFlag", v)?;
        }
        if let Some(v) = self.error_line.as_ref() {
            struct_ser.serialize_field("errorLine", v)?;
        }
        if let Some(v) = self.model_flag.as_ref() {
            struct_ser.serialize_field("modelFlag", v)?;
        }
        if let Some(v) = self.effort_flag.as_ref() {
            struct_ser.serialize_field("effortFlag", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveDeclaration {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "tool_id",
            "toolId",
            "transport",
            "program",
            "args",
            "content",
            "interrupt",
            "resume_flag",
            "resumeFlag",
            "error_line",
            "errorLine",
            "model_flag",
            "modelFlag",
            "effort_flag",
            "effortFlag",
        ];

        enum GeneratedField {
            ToolId,
            Transport,
            Program,
            Args,
            Content,
            Interrupt,
            ResumeFlag,
            ErrorLine,
            ModelFlag,
            EffortFlag,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "toolId" | "tool_id" => Ok(GeneratedField::ToolId),
                            "transport" => Ok(GeneratedField::Transport),
                            "program" => Ok(GeneratedField::Program),
                            "args" => Ok(GeneratedField::Args),
                            "content" => Ok(GeneratedField::Content),
                            "interrupt" => Ok(GeneratedField::Interrupt),
                            "resumeFlag" | "resume_flag" => Ok(GeneratedField::ResumeFlag),
                            "errorLine" | "error_line" => Ok(GeneratedField::ErrorLine),
                            "modelFlag" | "model_flag" => Ok(GeneratedField::ModelFlag),
                            "effortFlag" | "effort_flag" => Ok(GeneratedField::EffortFlag),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveDeclaration;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveDeclaration")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveDeclaration, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut tool_id__ = None;
                let mut transport__ = None;
                let mut program__ = None;
                let mut args__ = None;
                let mut content__ = None;
                let mut interrupt__ = None;
                let mut resume_flag__ = None;
                let mut error_line__ = None;
                let mut model_flag__ = None;
                let mut effort_flag__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ToolId => {
                            if tool_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("toolId"));
                            }
                            tool_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Transport => {
                            if transport__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transport"));
                            }
                            transport__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Program => {
                            if program__.is_some() {
                                return Err(serde::de::Error::duplicate_field("program"));
                            }
                            program__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Args => {
                            if args__.is_some() {
                                return Err(serde::de::Error::duplicate_field("args"));
                            }
                            args__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Content => {
                            if content__.is_some() {
                                return Err(serde::de::Error::duplicate_field("content"));
                            }
                            content__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Interrupt => {
                            if interrupt__.is_some() {
                                return Err(serde::de::Error::duplicate_field("interrupt"));
                            }
                            interrupt__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ResumeFlag => {
                            if resume_flag__.is_some() {
                                return Err(serde::de::Error::duplicate_field("resumeFlag"));
                            }
                            resume_flag__ = map_.next_value()?;
                        }
                        GeneratedField::ErrorLine => {
                            if error_line__.is_some() {
                                return Err(serde::de::Error::duplicate_field("errorLine"));
                            }
                            error_line__ = map_.next_value()?;
                        }
                        GeneratedField::ModelFlag => {
                            if model_flag__.is_some() {
                                return Err(serde::de::Error::duplicate_field("modelFlag"));
                            }
                            model_flag__ = map_.next_value()?;
                        }
                        GeneratedField::EffortFlag => {
                            if effort_flag__.is_some() {
                                return Err(serde::de::Error::duplicate_field("effortFlag"));
                            }
                            effort_flag__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveDeclaration {
                    tool_id: tool_id__.unwrap_or_default(),
                    transport: transport__.unwrap_or_default(),
                    program: program__.unwrap_or_default(),
                    args: args__.unwrap_or_default(),
                    content: content__.unwrap_or_default(),
                    interrupt: interrupt__.unwrap_or_default(),
                    resume_flag: resume_flag__,
                    error_line: error_line__,
                    model_flag: model_flag__,
                    effort_flag: effort_flag__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveDeclaration", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveDone {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.reason.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveDone", len)?;
        if let Some(v) = self.reason.as_ref() {
            match v {
                ai_drive_done::Reason::Completed(v) => {
                    struct_ser.serialize_field("completed", v)?;
                }
                ai_drive_done::Reason::Failed(v) => {
                    struct_ser.serialize_field("failed", v)?;
                }
                ai_drive_done::Reason::Interrupted(v) => {
                    struct_ser.serialize_field("interrupted", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveDone {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "completed",
            "failed",
            "interrupted",
        ];

        enum GeneratedField {
            Completed,
            Failed,
            Interrupted,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "completed" => Ok(GeneratedField::Completed),
                            "failed" => Ok(GeneratedField::Failed),
                            "interrupted" => Ok(GeneratedField::Interrupted),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveDone;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveDone")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveDone, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut reason__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Completed => {
                            if reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("completed"));
                            }
                            reason__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_done::Reason::Completed)
;
                        }
                        GeneratedField::Failed => {
                            if reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("failed"));
                            }
                            reason__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_done::Reason::Failed)
;
                        }
                        GeneratedField::Interrupted => {
                            if reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("interrupted"));
                            }
                            reason__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_done::Reason::Interrupted)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveDone {
                    reason: reason__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveDone", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveEnv {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.name.is_empty() {
            len += 1;
        }
        if !self.value.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveEnv", len)?;
        if !self.name.is_empty() {
            struct_ser.serialize_field("name", &self.name)?;
        }
        if !self.value.is_empty() {
            struct_ser.serialize_field("value", &self.value)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveEnv {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "name",
            "value",
        ];

        enum GeneratedField {
            Name,
            Value,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "name" => Ok(GeneratedField::Name),
                            "value" => Ok(GeneratedField::Value),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveEnv;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveEnv")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveEnv, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut name__ = None;
                let mut value__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Name => {
                            if name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("name"));
                            }
                            name__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Value => {
                            if value__.is_some() {
                                return Err(serde::de::Error::duplicate_field("value"));
                            }
                            value__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveEnv {
                    name: name__.unwrap_or_default(),
                    value: value__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveEnv", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveFailedTurn {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.exit_code != 0 {
            len += 1;
        }
        if self.message.is_some() {
            len += 1;
        }
        if self.error_type.is_some() {
            len += 1;
        }
        if self.provider_limit_json.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveFailedTurn", len)?;
        if self.exit_code != 0 {
            struct_ser.serialize_field("exitCode", &self.exit_code)?;
        }
        if let Some(v) = self.message.as_ref() {
            struct_ser.serialize_field("message", v)?;
        }
        if let Some(v) = self.error_type.as_ref() {
            struct_ser.serialize_field("errorType", v)?;
        }
        if let Some(v) = self.provider_limit_json.as_ref() {
            struct_ser.serialize_field("providerLimitJson", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveFailedTurn {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "exit_code",
            "exitCode",
            "message",
            "error_type",
            "errorType",
            "provider_limit_json",
            "providerLimitJson",
        ];

        enum GeneratedField {
            ExitCode,
            Message,
            ErrorType,
            ProviderLimitJson,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "exitCode" | "exit_code" => Ok(GeneratedField::ExitCode),
                            "message" => Ok(GeneratedField::Message),
                            "errorType" | "error_type" => Ok(GeneratedField::ErrorType),
                            "providerLimitJson" | "provider_limit_json" => Ok(GeneratedField::ProviderLimitJson),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveFailedTurn;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveFailedTurn")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveFailedTurn, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut exit_code__ = None;
                let mut message__ = None;
                let mut error_type__ = None;
                let mut provider_limit_json__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ExitCode => {
                            if exit_code__.is_some() {
                                return Err(serde::de::Error::duplicate_field("exitCode"));
                            }
                            exit_code__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = map_.next_value()?;
                        }
                        GeneratedField::ErrorType => {
                            if error_type__.is_some() {
                                return Err(serde::de::Error::duplicate_field("errorType"));
                            }
                            error_type__ = map_.next_value()?;
                        }
                        GeneratedField::ProviderLimitJson => {
                            if provider_limit_json__.is_some() {
                                return Err(serde::de::Error::duplicate_field("providerLimitJson"));
                            }
                            provider_limit_json__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveFailedTurn {
                    exit_code: exit_code__.unwrap_or_default(),
                    message: message__,
                    error_type: error_type__,
                    provider_limit_json: provider_limit_json__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveFailedTurn", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveFileError {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.io_kind.is_empty() {
            len += 1;
        }
        if !self.message.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveFileError", len)?;
        if !self.io_kind.is_empty() {
            struct_ser.serialize_field("ioKind", &self.io_kind)?;
        }
        if !self.message.is_empty() {
            struct_ser.serialize_field("message", &self.message)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveFileError {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "io_kind",
            "ioKind",
            "message",
        ];

        enum GeneratedField {
            IoKind,
            Message,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ioKind" | "io_kind" => Ok(GeneratedField::IoKind),
                            "message" => Ok(GeneratedField::Message),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveFileError;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveFileError")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveFileError, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut io_kind__ = None;
                let mut message__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::IoKind => {
                            if io_kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ioKind"));
                            }
                            io_kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveFileError {
                    io_kind: io_kind__.unwrap_or_default(),
                    message: message__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveFileError", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveInfo {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.transport.is_empty() {
            len += 1;
        }
        if self.supports_interrupt {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveInfo", len)?;
        if !self.transport.is_empty() {
            struct_ser.serialize_field("transport", &self.transport)?;
        }
        if self.supports_interrupt {
            struct_ser.serialize_field("supportsInterrupt", &self.supports_interrupt)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveInfo {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "transport",
            "supports_interrupt",
            "supportsInterrupt",
        ];

        enum GeneratedField {
            Transport,
            SupportsInterrupt,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "transport" => Ok(GeneratedField::Transport),
                            "supportsInterrupt" | "supports_interrupt" => Ok(GeneratedField::SupportsInterrupt),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveInfo;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveInfo")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveInfo, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut transport__ = None;
                let mut supports_interrupt__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Transport => {
                            if transport__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transport"));
                            }
                            transport__ = Some(map_.next_value()?);
                        }
                        GeneratedField::SupportsInterrupt => {
                            if supports_interrupt__.is_some() {
                                return Err(serde::de::Error::duplicate_field("supportsInterrupt"));
                            }
                            supports_interrupt__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveInfo {
                    transport: transport__.unwrap_or_default(),
                    supports_interrupt: supports_interrupt__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveInfo", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveInfoRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.drive.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveInfoRequest", len)?;
        if let Some(v) = self.drive.as_ref() {
            struct_ser.serialize_field("drive", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveInfoRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "drive",
        ];

        enum GeneratedField {
            Drive,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "drive" => Ok(GeneratedField::Drive),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveInfoRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveInfoRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveInfoRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut drive__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Drive => {
                            if drive__.is_some() {
                                return Err(serde::de::Error::duplicate_field("drive"));
                            }
                            drive__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveInfoRequest {
                    drive: drive__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveInfoRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveInterruptReply {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.found {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveInterruptReply", len)?;
        if self.found {
            struct_ser.serialize_field("found", &self.found)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveInterruptReply {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "found",
        ];

        enum GeneratedField {
            Found,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "found" => Ok(GeneratedField::Found),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveInterruptReply;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveInterruptReply")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveInterruptReply, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut found__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Found => {
                            if found__.is_some() {
                                return Err(serde::de::Error::duplicate_field("found"));
                            }
                            found__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveInterruptReply {
                    found: found__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveInterruptReply", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveInterruptRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveInterruptRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveInterruptRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
        ];

        enum GeneratedField {
            ConnectionId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveInterruptRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveInterruptRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveInterruptRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveInterruptRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveInterruptRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveNativeActivity {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.source.is_empty() {
            len += 1;
        }
        if !self.payload_json.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveNativeActivity", len)?;
        if !self.source.is_empty() {
            struct_ser.serialize_field("source", &self.source)?;
        }
        if !self.payload_json.is_empty() {
            struct_ser.serialize_field("payloadJson", &self.payload_json)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveNativeActivity {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "source",
            "payload_json",
            "payloadJson",
        ];

        enum GeneratedField {
            Source,
            PayloadJson,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "source" => Ok(GeneratedField::Source),
                            "payloadJson" | "payload_json" => Ok(GeneratedField::PayloadJson),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveNativeActivity;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveNativeActivity")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveNativeActivity, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut source__ = None;
                let mut payload_json__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Source => {
                            if source__.is_some() {
                                return Err(serde::de::Error::duplicate_field("source"));
                            }
                            source__ = Some(map_.next_value()?);
                        }
                        GeneratedField::PayloadJson => {
                            if payload_json__.is_some() {
                                return Err(serde::de::Error::duplicate_field("payloadJson"));
                            }
                            payload_json__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveNativeActivity {
                    source: source__.unwrap_or_default(),
                    payload_json: payload_json__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveNativeActivity", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDrivePermissionAnswer {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.request_id != 0 {
            len += 1;
        }
        if !self.decision.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDrivePermissionAnswer", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if self.request_id != 0 {
            struct_ser.serialize_field("requestId", ToString::to_string(&self.request_id).as_str())?;
        }
        if !self.decision.is_empty() {
            struct_ser.serialize_field("decision", &self.decision)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDrivePermissionAnswer {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "request_id",
            "requestId",
            "decision",
        ];

        enum GeneratedField {
            ConnectionId,
            RequestId,
            Decision,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "requestId" | "request_id" => Ok(GeneratedField::RequestId),
                            "decision" => Ok(GeneratedField::Decision),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDrivePermissionAnswer;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDrivePermissionAnswer")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDrivePermissionAnswer, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut request_id__ = None;
                let mut decision__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::RequestId => {
                            if request_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("requestId"));
                            }
                            request_id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Decision => {
                            if decision__.is_some() {
                                return Err(serde::de::Error::duplicate_field("decision"));
                            }
                            decision__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDrivePermissionAnswer {
                    connection_id: connection_id__.unwrap_or_default(),
                    request_id: request_id__.unwrap_or_default(),
                    decision: decision__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDrivePermissionAnswer", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDrivePermissionAnswerReply {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.found {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDrivePermissionAnswerReply", len)?;
        if self.found {
            struct_ser.serialize_field("found", &self.found)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDrivePermissionAnswerReply {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "found",
        ];

        enum GeneratedField {
            Found,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "found" => Ok(GeneratedField::Found),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDrivePermissionAnswerReply;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDrivePermissionAnswerReply")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDrivePermissionAnswerReply, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut found__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Found => {
                            if found__.is_some() {
                                return Err(serde::de::Error::duplicate_field("found"));
                            }
                            found__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDrivePermissionAnswerReply {
                    found: found__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDrivePermissionAnswerReply", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDrivePermissionAsked {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.tool.is_empty() {
            len += 1;
        }
        if !self.summary.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDrivePermissionAsked", len)?;
        if !self.tool.is_empty() {
            struct_ser.serialize_field("tool", &self.tool)?;
        }
        if !self.summary.is_empty() {
            struct_ser.serialize_field("summary", &self.summary)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDrivePermissionAsked {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "tool",
            "summary",
        ];

        enum GeneratedField {
            Tool,
            Summary,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "tool" => Ok(GeneratedField::Tool),
                            "summary" => Ok(GeneratedField::Summary),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDrivePermissionAsked;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDrivePermissionAsked")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDrivePermissionAsked, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut tool__ = None;
                let mut summary__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Tool => {
                            if tool__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tool"));
                            }
                            tool__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Summary => {
                            if summary__.is_some() {
                                return Err(serde::de::Error::duplicate_field("summary"));
                            }
                            summary__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDrivePermissionAsked {
                    tool: tool__.unwrap_or_default(),
                    summary: summary__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDrivePermissionAsked", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDrivePermissionRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.request_id != 0 {
            len += 1;
        }
        if !self.tool.is_empty() {
            len += 1;
        }
        if !self.action.is_empty() {
            len += 1;
        }
        if self.agent.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDrivePermissionRequest", len)?;
        if self.request_id != 0 {
            struct_ser.serialize_field("requestId", ToString::to_string(&self.request_id).as_str())?;
        }
        if !self.tool.is_empty() {
            struct_ser.serialize_field("tool", &self.tool)?;
        }
        if !self.action.is_empty() {
            struct_ser.serialize_field("action", &self.action)?;
        }
        if let Some(v) = self.agent.as_ref() {
            struct_ser.serialize_field("agent", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDrivePermissionRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "request_id",
            "requestId",
            "tool",
            "action",
            "agent",
        ];

        enum GeneratedField {
            RequestId,
            Tool,
            Action,
            Agent,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "requestId" | "request_id" => Ok(GeneratedField::RequestId),
                            "tool" => Ok(GeneratedField::Tool),
                            "action" => Ok(GeneratedField::Action),
                            "agent" => Ok(GeneratedField::Agent),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDrivePermissionRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDrivePermissionRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDrivePermissionRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut request_id__ = None;
                let mut tool__ = None;
                let mut action__ = None;
                let mut agent__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::RequestId => {
                            if request_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("requestId"));
                            }
                            request_id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Tool => {
                            if tool__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tool"));
                            }
                            tool__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Action => {
                            if action__.is_some() {
                                return Err(serde::de::Error::duplicate_field("action"));
                            }
                            action__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Agent => {
                            if agent__.is_some() {
                                return Err(serde::de::Error::duplicate_field("agent"));
                            }
                            agent__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDrivePermissionRequest {
                    request_id: request_id__.unwrap_or_default(),
                    tool: tool__.unwrap_or_default(),
                    action: action__.unwrap_or_default(),
                    agent: agent__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDrivePermissionRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDrivePermissionWithdrawn {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.request_id != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDrivePermissionWithdrawn", len)?;
        if self.request_id != 0 {
            struct_ser.serialize_field("requestId", ToString::to_string(&self.request_id).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDrivePermissionWithdrawn {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "request_id",
            "requestId",
        ];

        enum GeneratedField {
            RequestId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "requestId" | "request_id" => Ok(GeneratedField::RequestId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDrivePermissionWithdrawn;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDrivePermissionWithdrawn")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDrivePermissionWithdrawn, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut request_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::RequestId => {
                            if request_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("requestId"));
                            }
                            request_id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDrivePermissionWithdrawn {
                    request_id: request_id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDrivePermissionWithdrawn", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutBatch {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.signals.is_empty() {
            len += 1;
        }
        if self.offset != 0 {
            len += 1;
        }
        if self.state.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutBatch", len)?;
        if !self.signals.is_empty() {
            struct_ser.serialize_field("signals", &self.signals)?;
        }
        if self.offset != 0 {
            struct_ser.serialize_field("offset", ToString::to_string(&self.offset).as_str())?;
        }
        if let Some(v) = self.state.as_ref() {
            struct_ser.serialize_field("state", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutBatch {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "signals",
            "offset",
            "state",
        ];

        enum GeneratedField {
            Signals,
            Offset,
            State,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "signals" => Ok(GeneratedField::Signals),
                            "offset" => Ok(GeneratedField::Offset),
                            "state" => Ok(GeneratedField::State),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutBatch;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutBatch")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutBatch, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut signals__ = None;
                let mut offset__ = None;
                let mut state__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Signals => {
                            if signals__.is_some() {
                                return Err(serde::de::Error::duplicate_field("signals"));
                            }
                            signals__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Offset => {
                            if offset__.is_some() {
                                return Err(serde::de::Error::duplicate_field("offset"));
                            }
                            offset__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::State => {
                            if state__.is_some() {
                                return Err(serde::de::Error::duplicate_field("state"));
                            }
                            state__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutBatch {
                    signals: signals__.unwrap_or_default(),
                    offset: offset__.unwrap_or_default(),
                    state: state__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutBatch", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutContext {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.observed_at_ms != 0 {
            len += 1;
        }
        if self.used_tokens != 0 {
            len += 1;
        }
        if self.context_window_tokens.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutContext", len)?;
        if self.observed_at_ms != 0 {
            struct_ser.serialize_field("observedAtMs", ToString::to_string(&self.observed_at_ms).as_str())?;
        }
        if self.used_tokens != 0 {
            struct_ser.serialize_field("usedTokens", ToString::to_string(&self.used_tokens).as_str())?;
        }
        if let Some(v) = self.context_window_tokens.as_ref() {
            struct_ser.serialize_field("contextWindowTokens", ToString::to_string(&v).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutContext {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "observed_at_ms",
            "observedAtMs",
            "used_tokens",
            "usedTokens",
            "context_window_tokens",
            "contextWindowTokens",
        ];

        enum GeneratedField {
            ObservedAtMs,
            UsedTokens,
            ContextWindowTokens,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "observedAtMs" | "observed_at_ms" => Ok(GeneratedField::ObservedAtMs),
                            "usedTokens" | "used_tokens" => Ok(GeneratedField::UsedTokens),
                            "contextWindowTokens" | "context_window_tokens" => Ok(GeneratedField::ContextWindowTokens),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutContext;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutContext")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutContext, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut observed_at_ms__ = None;
                let mut used_tokens__ = None;
                let mut context_window_tokens__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ObservedAtMs => {
                            if observed_at_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("observedAtMs"));
                            }
                            observed_at_ms__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::UsedTokens => {
                            if used_tokens__.is_some() {
                                return Err(serde::de::Error::duplicate_field("usedTokens"));
                            }
                            used_tokens__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::ContextWindowTokens => {
                            if context_window_tokens__.is_some() {
                                return Err(serde::de::Error::duplicate_field("contextWindowTokens"));
                            }
                            context_window_tokens__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutContext {
                    observed_at_ms: observed_at_ms__.unwrap_or_default(),
                    used_tokens: used_tokens__.unwrap_or_default(),
                    context_window_tokens: context_window_tokens__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutContext", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutHalt {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.error_type.is_empty() {
            len += 1;
        }
        if !self.message.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutHalt", len)?;
        if !self.error_type.is_empty() {
            struct_ser.serialize_field("errorType", &self.error_type)?;
        }
        if !self.message.is_empty() {
            struct_ser.serialize_field("message", &self.message)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutHalt {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "error_type",
            "errorType",
            "message",
        ];

        enum GeneratedField {
            ErrorType,
            Message,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "errorType" | "error_type" => Ok(GeneratedField::ErrorType),
                            "message" => Ok(GeneratedField::Message),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutHalt;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutHalt")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutHalt, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut error_type__ = None;
                let mut message__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ErrorType => {
                            if error_type__.is_some() {
                                return Err(serde::de::Error::duplicate_field("errorType"));
                            }
                            error_type__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutHalt {
                    error_type: error_type__.unwrap_or_default(),
                    message: message__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutHalt", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutPrompt {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.title.is_empty() {
            len += 1;
        }
        if !self.options.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutPrompt", len)?;
        if !self.title.is_empty() {
            struct_ser.serialize_field("title", &self.title)?;
        }
        if !self.options.is_empty() {
            struct_ser.serialize_field("options", &self.options)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutPrompt {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "title",
            "options",
        ];

        enum GeneratedField {
            Title,
            Options,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "title" => Ok(GeneratedField::Title),
                            "options" => Ok(GeneratedField::Options),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutPrompt;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutPrompt")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutPrompt, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut title__ = None;
                let mut options__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Title => {
                            if title__.is_some() {
                                return Err(serde::de::Error::duplicate_field("title"));
                            }
                            title__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Options => {
                            if options__.is_some() {
                                return Err(serde::de::Error::duplicate_field("options"));
                            }
                            options__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutPrompt {
                    title: title__.unwrap_or_default(),
                    options: options__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutPrompt", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutQuestion {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.id.is_empty() {
            len += 1;
        }
        if self.at_unix_nanos != 0 {
            len += 1;
        }
        if self.at_offset_seconds != 0 {
            len += 1;
        }
        if !self.questions.is_empty() {
            len += 1;
        }
        if self.structured_reply {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutQuestion", len)?;
        if !self.id.is_empty() {
            struct_ser.serialize_field("id", &self.id)?;
        }
        if self.at_unix_nanos != 0 {
            struct_ser.serialize_field("atUnixNanos", ToString::to_string(&self.at_unix_nanos).as_str())?;
        }
        if self.at_offset_seconds != 0 {
            struct_ser.serialize_field("atOffsetSeconds", &self.at_offset_seconds)?;
        }
        if !self.questions.is_empty() {
            struct_ser.serialize_field("questions", &self.questions)?;
        }
        if self.structured_reply {
            struct_ser.serialize_field("structuredReply", &self.structured_reply)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutQuestion {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "at_unix_nanos",
            "atUnixNanos",
            "at_offset_seconds",
            "atOffsetSeconds",
            "questions",
            "structured_reply",
            "structuredReply",
        ];

        enum GeneratedField {
            Id,
            AtUnixNanos,
            AtOffsetSeconds,
            Questions,
            StructuredReply,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "atUnixNanos" | "at_unix_nanos" => Ok(GeneratedField::AtUnixNanos),
                            "atOffsetSeconds" | "at_offset_seconds" => Ok(GeneratedField::AtOffsetSeconds),
                            "questions" => Ok(GeneratedField::Questions),
                            "structuredReply" | "structured_reply" => Ok(GeneratedField::StructuredReply),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutQuestion;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutQuestion")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutQuestion, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut at_unix_nanos__ = None;
                let mut at_offset_seconds__ = None;
                let mut questions__ = None;
                let mut structured_reply__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::AtUnixNanos => {
                            if at_unix_nanos__.is_some() {
                                return Err(serde::de::Error::duplicate_field("atUnixNanos"));
                            }
                            at_unix_nanos__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::AtOffsetSeconds => {
                            if at_offset_seconds__.is_some() {
                                return Err(serde::de::Error::duplicate_field("atOffsetSeconds"));
                            }
                            at_offset_seconds__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Questions => {
                            if questions__.is_some() {
                                return Err(serde::de::Error::duplicate_field("questions"));
                            }
                            questions__ = Some(map_.next_value()?);
                        }
                        GeneratedField::StructuredReply => {
                            if structured_reply__.is_some() {
                                return Err(serde::de::Error::duplicate_field("structuredReply"));
                            }
                            structured_reply__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutQuestion {
                    id: id__.unwrap_or_default(),
                    at_unix_nanos: at_unix_nanos__.unwrap_or_default(),
                    at_offset_seconds: at_offset_seconds__.unwrap_or_default(),
                    questions: questions__.unwrap_or_default(),
                    structured_reply: structured_reply__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutQuestion", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutRead {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.path.is_empty() {
            len += 1;
        }
        if !self.session.is_empty() {
            len += 1;
        }
        if self.live_after_unix_nanos != 0 {
            len += 1;
        }
        if self.offset != 0 {
            len += 1;
        }
        if self.state.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutRead", len)?;
        if !self.path.is_empty() {
            struct_ser.serialize_field("path", &self.path)?;
        }
        if !self.session.is_empty() {
            struct_ser.serialize_field("session", &self.session)?;
        }
        if self.live_after_unix_nanos != 0 {
            struct_ser.serialize_field("liveAfterUnixNanos", ToString::to_string(&self.live_after_unix_nanos).as_str())?;
        }
        if self.offset != 0 {
            struct_ser.serialize_field("offset", ToString::to_string(&self.offset).as_str())?;
        }
        if let Some(v) = self.state.as_ref() {
            struct_ser.serialize_field("state", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutRead {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "path",
            "session",
            "live_after_unix_nanos",
            "liveAfterUnixNanos",
            "offset",
            "state",
        ];

        enum GeneratedField {
            Path,
            Session,
            LiveAfterUnixNanos,
            Offset,
            State,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "path" => Ok(GeneratedField::Path),
                            "session" => Ok(GeneratedField::Session),
                            "liveAfterUnixNanos" | "live_after_unix_nanos" => Ok(GeneratedField::LiveAfterUnixNanos),
                            "offset" => Ok(GeneratedField::Offset),
                            "state" => Ok(GeneratedField::State),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutRead;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutRead")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutRead, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut path__ = None;
                let mut session__ = None;
                let mut live_after_unix_nanos__ = None;
                let mut offset__ = None;
                let mut state__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Path => {
                            if path__.is_some() {
                                return Err(serde::de::Error::duplicate_field("path"));
                            }
                            path__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Session => {
                            if session__.is_some() {
                                return Err(serde::de::Error::duplicate_field("session"));
                            }
                            session__ = Some(map_.next_value()?);
                        }
                        GeneratedField::LiveAfterUnixNanos => {
                            if live_after_unix_nanos__.is_some() {
                                return Err(serde::de::Error::duplicate_field("liveAfterUnixNanos"));
                            }
                            live_after_unix_nanos__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Offset => {
                            if offset__.is_some() {
                                return Err(serde::de::Error::duplicate_field("offset"));
                            }
                            offset__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::State => {
                            if state__.is_some() {
                                return Err(serde::de::Error::duplicate_field("state"));
                            }
                            state__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutRead {
                    path: path__.unwrap_or_default(),
                    session: session__.unwrap_or_default(),
                    live_after_unix_nanos: live_after_unix_nanos__.unwrap_or_default(),
                    offset: offset__.unwrap_or_default(),
                    state: state__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutRead", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutSignal {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.signal.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutSignal", len)?;
        if let Some(v) = self.signal.as_ref() {
            match v {
                ai_drive_rollout_signal::Signal::Halted(v) => {
                    struct_ser.serialize_field("halted", v)?;
                }
                ai_drive_rollout_signal::Signal::Resumed(v) => {
                    struct_ser.serialize_field("resumed", v)?;
                }
                ai_drive_rollout_signal::Signal::Usage(v) => {
                    struct_ser.serialize_field("usage", v)?;
                }
                ai_drive_rollout_signal::Signal::Context(v) => {
                    struct_ser.serialize_field("context", v)?;
                }
                ai_drive_rollout_signal::Signal::Question(v) => {
                    struct_ser.serialize_field("question", v)?;
                }
                ai_drive_rollout_signal::Signal::UserInput(v) => {
                    struct_ser.serialize_field("userInput", v)?;
                }
                ai_drive_rollout_signal::Signal::ActivityJson(v) => {
                    struct_ser.serialize_field("activityJson", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutSignal {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "halted",
            "resumed",
            "usage",
            "context",
            "question",
            "user_input",
            "userInput",
            "activity_json",
            "activityJson",
        ];

        enum GeneratedField {
            Halted,
            Resumed,
            Usage,
            Context,
            Question,
            UserInput,
            ActivityJson,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "halted" => Ok(GeneratedField::Halted),
                            "resumed" => Ok(GeneratedField::Resumed),
                            "usage" => Ok(GeneratedField::Usage),
                            "context" => Ok(GeneratedField::Context),
                            "question" => Ok(GeneratedField::Question),
                            "userInput" | "user_input" => Ok(GeneratedField::UserInput),
                            "activityJson" | "activity_json" => Ok(GeneratedField::ActivityJson),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutSignal;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutSignal")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutSignal, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut signal__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Halted => {
                            if signal__.is_some() {
                                return Err(serde::de::Error::duplicate_field("halted"));
                            }
                            signal__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signal::Signal::Halted)
;
                        }
                        GeneratedField::Resumed => {
                            if signal__.is_some() {
                                return Err(serde::de::Error::duplicate_field("resumed"));
                            }
                            signal__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signal::Signal::Resumed)
;
                        }
                        GeneratedField::Usage => {
                            if signal__.is_some() {
                                return Err(serde::de::Error::duplicate_field("usage"));
                            }
                            signal__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signal::Signal::Usage)
;
                        }
                        GeneratedField::Context => {
                            if signal__.is_some() {
                                return Err(serde::de::Error::duplicate_field("context"));
                            }
                            signal__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signal::Signal::Context)
;
                        }
                        GeneratedField::Question => {
                            if signal__.is_some() {
                                return Err(serde::de::Error::duplicate_field("question"));
                            }
                            signal__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signal::Signal::Question)
;
                        }
                        GeneratedField::UserInput => {
                            if signal__.is_some() {
                                return Err(serde::de::Error::duplicate_field("userInput"));
                            }
                            signal__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signal::Signal::UserInput)
;
                        }
                        GeneratedField::ActivityJson => {
                            if signal__.is_some() {
                                return Err(serde::de::Error::duplicate_field("activityJson"));
                            }
                            signal__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signal::Signal::ActivityJson);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutSignal {
                    signal: signal__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutSignal", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutSignals {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.result.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutSignals", len)?;
        if let Some(v) = self.result.as_ref() {
            match v {
                ai_drive_rollout_signals::Result::Batch(v) => {
                    struct_ser.serialize_field("batch", v)?;
                }
                ai_drive_rollout_signals::Result::Error(v) => {
                    struct_ser.serialize_field("error", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutSignals {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "batch",
            "error",
        ];

        enum GeneratedField {
            Batch,
            Error,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "batch" => Ok(GeneratedField::Batch),
                            "error" => Ok(GeneratedField::Error),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutSignals;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutSignals")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutSignals, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut result__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Batch => {
                            if result__.is_some() {
                                return Err(serde::de::Error::duplicate_field("batch"));
                            }
                            result__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signals::Result::Batch)
;
                        }
                        GeneratedField::Error => {
                            if result__.is_some() {
                                return Err(serde::de::Error::duplicate_field("error"));
                            }
                            result__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_rollout_signals::Result::Error)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutSignals {
                    result: result__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutSignals", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutState {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.verified {
            len += 1;
        }
        if self.structured_question_replies {
            len += 1;
        }
        if !self.models.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutState", len)?;
        if self.verified {
            struct_ser.serialize_field("verified", &self.verified)?;
        }
        if self.structured_question_replies {
            struct_ser.serialize_field("structuredQuestionReplies", &self.structured_question_replies)?;
        }
        if !self.models.is_empty() {
            struct_ser.serialize_field("models", &self.models)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutState {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "verified",
            "structured_question_replies",
            "structuredQuestionReplies",
            "models",
        ];

        enum GeneratedField {
            Verified,
            StructuredQuestionReplies,
            Models,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "verified" => Ok(GeneratedField::Verified),
                            "structuredQuestionReplies" | "structured_question_replies" => Ok(GeneratedField::StructuredQuestionReplies),
                            "models" => Ok(GeneratedField::Models),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutState;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutState")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutState, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut verified__ = None;
                let mut structured_question_replies__ = None;
                let mut models__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Verified => {
                            if verified__.is_some() {
                                return Err(serde::de::Error::duplicate_field("verified"));
                            }
                            verified__ = Some(map_.next_value()?);
                        }
                        GeneratedField::StructuredQuestionReplies => {
                            if structured_question_replies__.is_some() {
                                return Err(serde::de::Error::duplicate_field("structuredQuestionReplies"));
                            }
                            structured_question_replies__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Models => {
                            if models__.is_some() {
                                return Err(serde::de::Error::duplicate_field("models"));
                            }
                            models__ = Some(
                                map_.next_value::<std::collections::HashMap<_, _>>()?
                            );
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutState {
                    verified: verified__.unwrap_or_default(),
                    structured_question_replies: structured_question_replies__.unwrap_or_default(),
                    models: models__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutState", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRolloutUsage {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.response_id.is_empty() {
            len += 1;
        }
        if self.model.is_some() {
            len += 1;
        }
        if self.tokens_in != 0 {
            len += 1;
        }
        if self.tokens_out != 0 {
            len += 1;
        }
        if self.cache_read_in != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRolloutUsage", len)?;
        if !self.response_id.is_empty() {
            struct_ser.serialize_field("responseId", &self.response_id)?;
        }
        if let Some(v) = self.model.as_ref() {
            struct_ser.serialize_field("model", v)?;
        }
        if self.tokens_in != 0 {
            struct_ser.serialize_field("tokensIn", ToString::to_string(&self.tokens_in).as_str())?;
        }
        if self.tokens_out != 0 {
            struct_ser.serialize_field("tokensOut", ToString::to_string(&self.tokens_out).as_str())?;
        }
        if self.cache_read_in != 0 {
            struct_ser.serialize_field("cacheReadIn", ToString::to_string(&self.cache_read_in).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRolloutUsage {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "response_id",
            "responseId",
            "model",
            "tokens_in",
            "tokensIn",
            "tokens_out",
            "tokensOut",
            "cache_read_in",
            "cacheReadIn",
        ];

        enum GeneratedField {
            ResponseId,
            Model,
            TokensIn,
            TokensOut,
            CacheReadIn,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "responseId" | "response_id" => Ok(GeneratedField::ResponseId),
                            "model" => Ok(GeneratedField::Model),
                            "tokensIn" | "tokens_in" => Ok(GeneratedField::TokensIn),
                            "tokensOut" | "tokens_out" => Ok(GeneratedField::TokensOut),
                            "cacheReadIn" | "cache_read_in" => Ok(GeneratedField::CacheReadIn),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRolloutUsage;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRolloutUsage")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRolloutUsage, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut response_id__ = None;
                let mut model__ = None;
                let mut tokens_in__ = None;
                let mut tokens_out__ = None;
                let mut cache_read_in__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ResponseId => {
                            if response_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("responseId"));
                            }
                            response_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Model => {
                            if model__.is_some() {
                                return Err(serde::de::Error::duplicate_field("model"));
                            }
                            model__ = map_.next_value()?;
                        }
                        GeneratedField::TokensIn => {
                            if tokens_in__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokensIn"));
                            }
                            tokens_in__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::TokensOut => {
                            if tokens_out__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokensOut"));
                            }
                            tokens_out__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheReadIn => {
                            if cache_read_in__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheReadIn"));
                            }
                            cache_read_in__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRolloutUsage {
                    response_id: response_id__.unwrap_or_default(),
                    model: model__,
                    tokens_in: tokens_in__.unwrap_or_default(),
                    tokens_out: tokens_out__.unwrap_or_default(),
                    cache_read_in: cache_read_in__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRolloutUsage", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRunFailure {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.kind.is_empty() {
            len += 1;
        }
        if !self.program.is_empty() {
            len += 1;
        }
        if !self.message.is_empty() {
            len += 1;
        }
        if !self.io_kind.is_empty() {
            len += 1;
        }
        if self.registered {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRunFailure", len)?;
        if !self.kind.is_empty() {
            struct_ser.serialize_field("kind", &self.kind)?;
        }
        if !self.program.is_empty() {
            struct_ser.serialize_field("program", &self.program)?;
        }
        if !self.message.is_empty() {
            struct_ser.serialize_field("message", &self.message)?;
        }
        if !self.io_kind.is_empty() {
            struct_ser.serialize_field("ioKind", &self.io_kind)?;
        }
        if self.registered {
            struct_ser.serialize_field("registered", &self.registered)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRunFailure {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "kind",
            "program",
            "message",
            "io_kind",
            "ioKind",
            "registered",
        ];

        enum GeneratedField {
            Kind,
            Program,
            Message,
            IoKind,
            Registered,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "kind" => Ok(GeneratedField::Kind),
                            "program" => Ok(GeneratedField::Program),
                            "message" => Ok(GeneratedField::Message),
                            "ioKind" | "io_kind" => Ok(GeneratedField::IoKind),
                            "registered" => Ok(GeneratedField::Registered),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRunFailure;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRunFailure")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRunFailure, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut kind__ = None;
                let mut program__ = None;
                let mut message__ = None;
                let mut io_kind__ = None;
                let mut registered__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Program => {
                            if program__.is_some() {
                                return Err(serde::de::Error::duplicate_field("program"));
                            }
                            program__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = Some(map_.next_value()?);
                        }
                        GeneratedField::IoKind => {
                            if io_kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ioKind"));
                            }
                            io_kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Registered => {
                            if registered__.is_some() {
                                return Err(serde::de::Error::duplicate_field("registered"));
                            }
                            registered__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRunFailure {
                    kind: kind__.unwrap_or_default(),
                    program: program__.unwrap_or_default(),
                    message: message__.unwrap_or_default(),
                    io_kind: io_kind__.unwrap_or_default(),
                    registered: registered__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRunFailure", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRunItem {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.event.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRunItem", len)?;
        if let Some(v) = self.event.as_ref() {
            match v {
                ai_drive_run_item::Event::Output(v) => {
                    struct_ser.serialize_field("output", v)?;
                }
                ai_drive_run_item::Event::PermissionAsked(v) => {
                    struct_ser.serialize_field("permissionAsked", v)?;
                }
                ai_drive_run_item::Event::Usage(v) => {
                    struct_ser.serialize_field("usage", v)?;
                }
                ai_drive_run_item::Event::NativeActivity(v) => {
                    struct_ser.serialize_field("nativeActivity", v)?;
                }
                ai_drive_run_item::Event::Finished(v) => {
                    struct_ser.serialize_field("finished", v)?;
                }
                ai_drive_run_item::Event::Failed(v) => {
                    struct_ser.serialize_field("failed", v)?;
                }
                ai_drive_run_item::Event::Started(v) => {
                    struct_ser.serialize_field("started", v)?;
                }
                ai_drive_run_item::Event::PermissionRequest(v) => {
                    struct_ser.serialize_field("permissionRequest", v)?;
                }
                ai_drive_run_item::Event::PermissionWithdrawn(v) => {
                    struct_ser.serialize_field("permissionWithdrawn", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRunItem {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "output",
            "permission_asked",
            "permissionAsked",
            "usage",
            "native_activity",
            "nativeActivity",
            "finished",
            "failed",
            "started",
            "permission_request",
            "permissionRequest",
            "permission_withdrawn",
            "permissionWithdrawn",
        ];

        enum GeneratedField {
            Output,
            PermissionAsked,
            Usage,
            NativeActivity,
            Finished,
            Failed,
            Started,
            PermissionRequest,
            PermissionWithdrawn,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "output" => Ok(GeneratedField::Output),
                            "permissionAsked" | "permission_asked" => Ok(GeneratedField::PermissionAsked),
                            "usage" => Ok(GeneratedField::Usage),
                            "nativeActivity" | "native_activity" => Ok(GeneratedField::NativeActivity),
                            "finished" => Ok(GeneratedField::Finished),
                            "failed" => Ok(GeneratedField::Failed),
                            "started" => Ok(GeneratedField::Started),
                            "permissionRequest" | "permission_request" => Ok(GeneratedField::PermissionRequest),
                            "permissionWithdrawn" | "permission_withdrawn" => Ok(GeneratedField::PermissionWithdrawn),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRunItem;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRunItem")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRunItem, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut event__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Output => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("output"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::Output);
                        }
                        GeneratedField::PermissionAsked => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("permissionAsked"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::PermissionAsked)
;
                        }
                        GeneratedField::Usage => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("usage"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::Usage)
;
                        }
                        GeneratedField::NativeActivity => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nativeActivity"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::NativeActivity)
;
                        }
                        GeneratedField::Finished => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("finished"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::Finished)
;
                        }
                        GeneratedField::Failed => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("failed"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::Failed)
;
                        }
                        GeneratedField::Started => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("started"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::Started)
;
                        }
                        GeneratedField::PermissionRequest => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("permissionRequest"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::PermissionRequest)
;
                        }
                        GeneratedField::PermissionWithdrawn => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("permissionWithdrawn"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_run_item::Event::PermissionWithdrawn)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRunItem {
                    event: event__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRunItem", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveRunRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.drive.is_some() {
            len += 1;
        }
        if !self.cwd.is_empty() {
            len += 1;
        }
        if !self.prompt.is_empty() {
            len += 1;
        }
        if self.model.is_some() {
            len += 1;
        }
        if self.effort.is_some() {
            len += 1;
        }
        if !self.role.is_empty() {
            len += 1;
        }
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.resume.is_some() {
            len += 1;
        }
        if self.session_cost_baseline_usd.is_some() {
            len += 1;
        }
        if self.mcp_config.is_some() {
            len += 1;
        }
        if self.permission_mode.is_some() {
            len += 1;
        }
        if !self.env.is_empty() {
            len += 1;
        }
        if !self.inherited_env.is_empty() {
            len += 1;
        }
        if self.journal_home.is_some() {
            len += 1;
        }
        if !self.project_id.is_empty() {
            len += 1;
        }
        if self.shared_daemon {
            len += 1;
        }
        if self.now_ms != 0 {
            len += 1;
        }
        if self.permission_bridge {
            len += 1;
        }
        if self.permission_timeout_ms.is_some() {
            len += 1;
        }
        if self.machine_home.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveRunRequest", len)?;
        if let Some(v) = self.drive.as_ref() {
            struct_ser.serialize_field("drive", v)?;
        }
        if !self.cwd.is_empty() {
            struct_ser.serialize_field("cwd", &self.cwd)?;
        }
        if !self.prompt.is_empty() {
            struct_ser.serialize_field("prompt", &self.prompt)?;
        }
        if let Some(v) = self.model.as_ref() {
            struct_ser.serialize_field("model", v)?;
        }
        if let Some(v) = self.effort.as_ref() {
            struct_ser.serialize_field("effort", v)?;
        }
        if !self.role.is_empty() {
            struct_ser.serialize_field("role", &self.role)?;
        }
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.resume.as_ref() {
            struct_ser.serialize_field("resume", v)?;
        }
        if let Some(v) = self.session_cost_baseline_usd.as_ref() {
            struct_ser.serialize_field("sessionCostBaselineUsd", v)?;
        }
        if let Some(v) = self.mcp_config.as_ref() {
            struct_ser.serialize_field("mcpConfig", v)?;
        }
        if let Some(v) = self.permission_mode.as_ref() {
            struct_ser.serialize_field("permissionMode", v)?;
        }
        if !self.env.is_empty() {
            struct_ser.serialize_field("env", &self.env)?;
        }
        if !self.inherited_env.is_empty() {
            struct_ser.serialize_field("inheritedEnv", &self.inherited_env)?;
        }
        if let Some(v) = self.journal_home.as_ref() {
            struct_ser.serialize_field("journalHome", v)?;
        }
        if !self.project_id.is_empty() {
            struct_ser.serialize_field("projectId", &self.project_id)?;
        }
        if self.shared_daemon {
            struct_ser.serialize_field("sharedDaemon", &self.shared_daemon)?;
        }
        if self.now_ms != 0 {
            struct_ser.serialize_field("nowMs", ToString::to_string(&self.now_ms).as_str())?;
        }
        if self.permission_bridge {
            struct_ser.serialize_field("permissionBridge", &self.permission_bridge)?;
        }
        if let Some(v) = self.permission_timeout_ms.as_ref() {
            struct_ser.serialize_field("permissionTimeoutMs", ToString::to_string(&v).as_str())?;
        }
        if let Some(v) = self.machine_home.as_ref() {
            struct_ser.serialize_field("machineHome", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveRunRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "drive",
            "cwd",
            "prompt",
            "model",
            "effort",
            "role",
            "connection_id",
            "connectionId",
            "resume",
            "session_cost_baseline_usd",
            "sessionCostBaselineUsd",
            "mcp_config",
            "mcpConfig",
            "permission_mode",
            "permissionMode",
            "env",
            "inherited_env",
            "inheritedEnv",
            "journal_home",
            "journalHome",
            "project_id",
            "projectId",
            "shared_daemon",
            "sharedDaemon",
            "now_ms",
            "nowMs",
            "permission_bridge",
            "permissionBridge",
            "permission_timeout_ms",
            "permissionTimeoutMs",
            "machine_home",
            "machineHome",
        ];

        enum GeneratedField {
            Drive,
            Cwd,
            Prompt,
            Model,
            Effort,
            Role,
            ConnectionId,
            Resume,
            SessionCostBaselineUsd,
            McpConfig,
            PermissionMode,
            Env,
            InheritedEnv,
            JournalHome,
            ProjectId,
            SharedDaemon,
            NowMs,
            PermissionBridge,
            PermissionTimeoutMs,
            MachineHome,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "drive" => Ok(GeneratedField::Drive),
                            "cwd" => Ok(GeneratedField::Cwd),
                            "prompt" => Ok(GeneratedField::Prompt),
                            "model" => Ok(GeneratedField::Model),
                            "effort" => Ok(GeneratedField::Effort),
                            "role" => Ok(GeneratedField::Role),
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "resume" => Ok(GeneratedField::Resume),
                            "sessionCostBaselineUsd" | "session_cost_baseline_usd" => Ok(GeneratedField::SessionCostBaselineUsd),
                            "mcpConfig" | "mcp_config" => Ok(GeneratedField::McpConfig),
                            "permissionMode" | "permission_mode" => Ok(GeneratedField::PermissionMode),
                            "env" => Ok(GeneratedField::Env),
                            "inheritedEnv" | "inherited_env" => Ok(GeneratedField::InheritedEnv),
                            "journalHome" | "journal_home" => Ok(GeneratedField::JournalHome),
                            "projectId" | "project_id" => Ok(GeneratedField::ProjectId),
                            "sharedDaemon" | "shared_daemon" => Ok(GeneratedField::SharedDaemon),
                            "nowMs" | "now_ms" => Ok(GeneratedField::NowMs),
                            "permissionBridge" | "permission_bridge" => Ok(GeneratedField::PermissionBridge),
                            "permissionTimeoutMs" | "permission_timeout_ms" => Ok(GeneratedField::PermissionTimeoutMs),
                            "machineHome" | "machine_home" => Ok(GeneratedField::MachineHome),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveRunRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveRunRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveRunRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut drive__ = None;
                let mut cwd__ = None;
                let mut prompt__ = None;
                let mut model__ = None;
                let mut effort__ = None;
                let mut role__ = None;
                let mut connection_id__ = None;
                let mut resume__ = None;
                let mut session_cost_baseline_usd__ = None;
                let mut mcp_config__ = None;
                let mut permission_mode__ = None;
                let mut env__ = None;
                let mut inherited_env__ = None;
                let mut journal_home__ = None;
                let mut project_id__ = None;
                let mut shared_daemon__ = None;
                let mut now_ms__ = None;
                let mut permission_bridge__ = None;
                let mut permission_timeout_ms__ = None;
                let mut machine_home__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Drive => {
                            if drive__.is_some() {
                                return Err(serde::de::Error::duplicate_field("drive"));
                            }
                            drive__ = map_.next_value()?;
                        }
                        GeneratedField::Cwd => {
                            if cwd__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cwd"));
                            }
                            cwd__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Prompt => {
                            if prompt__.is_some() {
                                return Err(serde::de::Error::duplicate_field("prompt"));
                            }
                            prompt__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Model => {
                            if model__.is_some() {
                                return Err(serde::de::Error::duplicate_field("model"));
                            }
                            model__ = map_.next_value()?;
                        }
                        GeneratedField::Effort => {
                            if effort__.is_some() {
                                return Err(serde::de::Error::duplicate_field("effort"));
                            }
                            effort__ = map_.next_value()?;
                        }
                        GeneratedField::Role => {
                            if role__.is_some() {
                                return Err(serde::de::Error::duplicate_field("role"));
                            }
                            role__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Resume => {
                            if resume__.is_some() {
                                return Err(serde::de::Error::duplicate_field("resume"));
                            }
                            resume__ = map_.next_value()?;
                        }
                        GeneratedField::SessionCostBaselineUsd => {
                            if session_cost_baseline_usd__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sessionCostBaselineUsd"));
                            }
                            session_cost_baseline_usd__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::McpConfig => {
                            if mcp_config__.is_some() {
                                return Err(serde::de::Error::duplicate_field("mcpConfig"));
                            }
                            mcp_config__ = map_.next_value()?;
                        }
                        GeneratedField::PermissionMode => {
                            if permission_mode__.is_some() {
                                return Err(serde::de::Error::duplicate_field("permissionMode"));
                            }
                            permission_mode__ = map_.next_value()?;
                        }
                        GeneratedField::Env => {
                            if env__.is_some() {
                                return Err(serde::de::Error::duplicate_field("env"));
                            }
                            env__ = Some(map_.next_value()?);
                        }
                        GeneratedField::InheritedEnv => {
                            if inherited_env__.is_some() {
                                return Err(serde::de::Error::duplicate_field("inheritedEnv"));
                            }
                            inherited_env__ = Some(map_.next_value()?);
                        }
                        GeneratedField::JournalHome => {
                            if journal_home__.is_some() {
                                return Err(serde::de::Error::duplicate_field("journalHome"));
                            }
                            journal_home__ = map_.next_value()?;
                        }
                        GeneratedField::ProjectId => {
                            if project_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("projectId"));
                            }
                            project_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::SharedDaemon => {
                            if shared_daemon__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sharedDaemon"));
                            }
                            shared_daemon__ = Some(map_.next_value()?);
                        }
                        GeneratedField::NowMs => {
                            if now_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nowMs"));
                            }
                            now_ms__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::PermissionBridge => {
                            if permission_bridge__.is_some() {
                                return Err(serde::de::Error::duplicate_field("permissionBridge"));
                            }
                            permission_bridge__ = Some(map_.next_value()?);
                        }
                        GeneratedField::PermissionTimeoutMs => {
                            if permission_timeout_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("permissionTimeoutMs"));
                            }
                            permission_timeout_ms__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::MachineHome => {
                            if machine_home__.is_some() {
                                return Err(serde::de::Error::duplicate_field("machineHome"));
                            }
                            machine_home__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveRunRequest {
                    drive: drive__,
                    cwd: cwd__.unwrap_or_default(),
                    prompt: prompt__.unwrap_or_default(),
                    model: model__,
                    effort: effort__,
                    role: role__.unwrap_or_default(),
                    connection_id: connection_id__.unwrap_or_default(),
                    resume: resume__,
                    session_cost_baseline_usd: session_cost_baseline_usd__,
                    mcp_config: mcp_config__,
                    permission_mode: permission_mode__,
                    env: env__.unwrap_or_default(),
                    inherited_env: inherited_env__.unwrap_or_default(),
                    journal_home: journal_home__,
                    project_id: project_id__.unwrap_or_default(),
                    shared_daemon: shared_daemon__.unwrap_or_default(),
                    now_ms: now_ms__.unwrap_or_default(),
                    permission_bridge: permission_bridge__.unwrap_or_default(),
                    permission_timeout_ms: permission_timeout_ms__,
                    machine_home: machine_home__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveRunRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveStatusLine {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.input.is_empty() {
            len += 1;
        }
        if self.observed_at_ms != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveStatusLine", len)?;
        if !self.input.is_empty() {
            struct_ser.serialize_field("input", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.input).as_str())?;
        }
        if self.observed_at_ms != 0 {
            struct_ser.serialize_field("observedAtMs", ToString::to_string(&self.observed_at_ms).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveStatusLine {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "input",
            "observed_at_ms",
            "observedAtMs",
        ];

        enum GeneratedField {
            Input,
            ObservedAtMs,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "input" => Ok(GeneratedField::Input),
                            "observedAtMs" | "observed_at_ms" => Ok(GeneratedField::ObservedAtMs),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveStatusLine;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveStatusLine")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveStatusLine, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut input__ = None;
                let mut observed_at_ms__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Input => {
                            if input__.is_some() {
                                return Err(serde::de::Error::duplicate_field("input"));
                            }
                            input__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::ObservedAtMs => {
                            if observed_at_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("observedAtMs"));
                            }
                            observed_at_ms__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveStatusLine {
                    input: input__.unwrap_or_default(),
                    observed_at_ms: observed_at_ms__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveStatusLine", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveStatusLineReading {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.report_json.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveStatusLineReading", len)?;
        if let Some(v) = self.report_json.as_ref() {
            struct_ser.serialize_field("reportJson", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveStatusLineReading {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "report_json",
            "reportJson",
        ];

        enum GeneratedField {
            ReportJson,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "reportJson" | "report_json" => Ok(GeneratedField::ReportJson),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveStatusLineReading;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveStatusLineReading")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveStatusLineReading, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut report_json__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ReportJson => {
                            if report_json__.is_some() {
                                return Err(serde::de::Error::duplicate_field("reportJson"));
                            }
                            report_json__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveStatusLineReading {
                    report_json: report_json__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveStatusLineReading", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveSubagent {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.agent_id.is_empty() {
            len += 1;
        }
        if !self.path.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveSubagent", len)?;
        if !self.agent_id.is_empty() {
            struct_ser.serialize_field("agentId", &self.agent_id)?;
        }
        if !self.path.is_empty() {
            struct_ser.serialize_field("path", &self.path)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveSubagent {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "agent_id",
            "agentId",
            "path",
        ];

        enum GeneratedField {
            AgentId,
            Path,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "agentId" | "agent_id" => Ok(GeneratedField::AgentId),
                            "path" => Ok(GeneratedField::Path),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveSubagent;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveSubagent")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveSubagent, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut agent_id__ = None;
                let mut path__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::AgentId => {
                            if agent_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("agentId"));
                            }
                            agent_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Path => {
                            if path__.is_some() {
                                return Err(serde::de::Error::duplicate_field("path"));
                            }
                            path__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveSubagent {
                    agent_id: agent_id__.unwrap_or_default(),
                    path: path__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveSubagent", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveSubagentList {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.transcript.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveSubagentList", len)?;
        if !self.transcript.is_empty() {
            struct_ser.serialize_field("transcript", &self.transcript)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveSubagentList {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "transcript",
        ];

        enum GeneratedField {
            Transcript,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "transcript" => Ok(GeneratedField::Transcript),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveSubagentList;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveSubagentList")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveSubagentList, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut transcript__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Transcript => {
                            if transcript__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transcript"));
                            }
                            transcript__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveSubagentList {
                    transcript: transcript__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveSubagentList", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveSubagents {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.subagents.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveSubagents", len)?;
        if !self.subagents.is_empty() {
            struct_ser.serialize_field("subagents", &self.subagents)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveSubagents {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "subagents",
        ];

        enum GeneratedField {
            Subagents,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "subagents" => Ok(GeneratedField::Subagents),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveSubagents;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveSubagents")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveSubagents, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut subagents__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Subagents => {
                            if subagents__.is_some() {
                                return Err(serde::de::Error::duplicate_field("subagents"));
                            }
                            subagents__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveSubagents {
                    subagents: subagents__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveSubagents", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveTranscriptBatch {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.restarted {
            len += 1;
        }
        if self.offset != 0 {
            len += 1;
        }
        if !self.rows.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveTranscriptBatch", len)?;
        if self.restarted {
            struct_ser.serialize_field("restarted", &self.restarted)?;
        }
        if self.offset != 0 {
            struct_ser.serialize_field("offset", ToString::to_string(&self.offset).as_str())?;
        }
        if !self.rows.is_empty() {
            struct_ser.serialize_field("rows", &self.rows)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveTranscriptBatch {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "restarted",
            "offset",
            "rows",
        ];

        enum GeneratedField {
            Restarted,
            Offset,
            Rows,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "restarted" => Ok(GeneratedField::Restarted),
                            "offset" => Ok(GeneratedField::Offset),
                            "rows" => Ok(GeneratedField::Rows),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveTranscriptBatch;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveTranscriptBatch")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveTranscriptBatch, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut restarted__ = None;
                let mut offset__ = None;
                let mut rows__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Restarted => {
                            if restarted__.is_some() {
                                return Err(serde::de::Error::duplicate_field("restarted"));
                            }
                            restarted__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Offset => {
                            if offset__.is_some() {
                                return Err(serde::de::Error::duplicate_field("offset"));
                            }
                            offset__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Rows => {
                            if rows__.is_some() {
                                return Err(serde::de::Error::duplicate_field("rows"));
                            }
                            rows__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveTranscriptBatch {
                    restarted: restarted__.unwrap_or_default(),
                    offset: offset__.unwrap_or_default(),
                    rows: rows__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveTranscriptBatch", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveTranscriptRead {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.path.is_empty() {
            len += 1;
        }
        if self.offset != 0 {
            len += 1;
        }
        if self.sidechain {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveTranscriptRead", len)?;
        if !self.path.is_empty() {
            struct_ser.serialize_field("path", &self.path)?;
        }
        if self.offset != 0 {
            struct_ser.serialize_field("offset", ToString::to_string(&self.offset).as_str())?;
        }
        if self.sidechain {
            struct_ser.serialize_field("sidechain", &self.sidechain)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveTranscriptRead {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "path",
            "offset",
            "sidechain",
        ];

        enum GeneratedField {
            Path,
            Offset,
            Sidechain,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "path" => Ok(GeneratedField::Path),
                            "offset" => Ok(GeneratedField::Offset),
                            "sidechain" => Ok(GeneratedField::Sidechain),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveTranscriptRead;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveTranscriptRead")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveTranscriptRead, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut path__ = None;
                let mut offset__ = None;
                let mut sidechain__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Path => {
                            if path__.is_some() {
                                return Err(serde::de::Error::duplicate_field("path"));
                            }
                            path__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Offset => {
                            if offset__.is_some() {
                                return Err(serde::de::Error::duplicate_field("offset"));
                            }
                            offset__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Sidechain => {
                            if sidechain__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sidechain"));
                            }
                            sidechain__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveTranscriptRead {
                    path: path__.unwrap_or_default(),
                    offset: offset__.unwrap_or_default(),
                    sidechain: sidechain__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveTranscriptRead", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveTranscriptRow {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.at != 0 {
            len += 1;
        }
        if self.row.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveTranscriptRow", len)?;
        if self.at != 0 {
            struct_ser.serialize_field("at", ToString::to_string(&self.at).as_str())?;
        }
        if let Some(v) = self.row.as_ref() {
            match v {
                ai_drive_transcript_row::Row::Message(v) => {
                    struct_ser.serialize_field("message", v)?;
                }
                ai_drive_transcript_row::Row::User(v) => {
                    struct_ser.serialize_field("user", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveTranscriptRow {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "at",
            "message",
            "user",
        ];

        enum GeneratedField {
            At,
            Message,
            User,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "at" => Ok(GeneratedField::At),
                            "message" => Ok(GeneratedField::Message),
                            "user" => Ok(GeneratedField::User),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveTranscriptRow;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveTranscriptRow")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveTranscriptRow, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut at__ = None;
                let mut row__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::At => {
                            if at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("at"));
                            }
                            at__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Message => {
                            if row__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            row__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_transcript_row::Row::Message)
;
                        }
                        GeneratedField::User => {
                            if row__.is_some() {
                                return Err(serde::de::Error::duplicate_field("user"));
                            }
                            row__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_transcript_row::Row::User)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveTranscriptRow {
                    at: at__.unwrap_or_default(),
                    row: row__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveTranscriptRow", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveTranscriptRows {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.result.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveTranscriptRows", len)?;
        if let Some(v) = self.result.as_ref() {
            match v {
                ai_drive_transcript_rows::Result::Batch(v) => {
                    struct_ser.serialize_field("batch", v)?;
                }
                ai_drive_transcript_rows::Result::Error(v) => {
                    struct_ser.serialize_field("error", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveTranscriptRows {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "batch",
            "error",
        ];

        enum GeneratedField {
            Batch,
            Error,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "batch" => Ok(GeneratedField::Batch),
                            "error" => Ok(GeneratedField::Error),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveTranscriptRows;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveTranscriptRows")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveTranscriptRows, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut result__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Batch => {
                            if result__.is_some() {
                                return Err(serde::de::Error::duplicate_field("batch"));
                            }
                            result__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_transcript_rows::Result::Batch)
;
                        }
                        GeneratedField::Error => {
                            if result__.is_some() {
                                return Err(serde::de::Error::duplicate_field("error"));
                            }
                            result__ = map_.next_value::<::std::option::Option<_>>()?.map(ai_drive_transcript_rows::Result::Error)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveTranscriptRows {
                    result: result__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveTranscriptRows", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveTurnFinished {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.done.is_some() {
            len += 1;
        }
        if self.session_id.is_some() {
            len += 1;
        }
        if self.session_cost_usd.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveTurnFinished", len)?;
        if let Some(v) = self.done.as_ref() {
            struct_ser.serialize_field("done", v)?;
        }
        if let Some(v) = self.session_id.as_ref() {
            struct_ser.serialize_field("sessionId", v)?;
        }
        if let Some(v) = self.session_cost_usd.as_ref() {
            struct_ser.serialize_field("sessionCostUsd", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveTurnFinished {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "done",
            "session_id",
            "sessionId",
            "session_cost_usd",
            "sessionCostUsd",
        ];

        enum GeneratedField {
            Done,
            SessionId,
            SessionCostUsd,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "done" => Ok(GeneratedField::Done),
                            "sessionId" | "session_id" => Ok(GeneratedField::SessionId),
                            "sessionCostUsd" | "session_cost_usd" => Ok(GeneratedField::SessionCostUsd),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveTurnFinished;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveTurnFinished")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveTurnFinished, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut done__ = None;
                let mut session_id__ = None;
                let mut session_cost_usd__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Done => {
                            if done__.is_some() {
                                return Err(serde::de::Error::duplicate_field("done"));
                            }
                            done__ = map_.next_value()?;
                        }
                        GeneratedField::SessionId => {
                            if session_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sessionId"));
                            }
                            session_id__ = map_.next_value()?;
                        }
                        GeneratedField::SessionCostUsd => {
                            if session_cost_usd__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sessionCostUsd"));
                            }
                            session_cost_usd__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveTurnFinished {
                    done: done__,
                    session_id: session_id__,
                    session_cost_usd: session_cost_usd__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveTurnFinished", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for AiDriveUsage {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.model.is_some() {
            len += 1;
        }
        if self.tokens_in != 0 {
            len += 1;
        }
        if self.tokens_out != 0 {
            len += 1;
        }
        if self.cache_read_in != 0 {
            len += 1;
        }
        if self.cost_usd.is_some() {
            len += 1;
        }
        if self.context.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.AiDriveUsage", len)?;
        if let Some(v) = self.model.as_ref() {
            struct_ser.serialize_field("model", v)?;
        }
        if self.tokens_in != 0 {
            struct_ser.serialize_field("tokensIn", ToString::to_string(&self.tokens_in).as_str())?;
        }
        if self.tokens_out != 0 {
            struct_ser.serialize_field("tokensOut", ToString::to_string(&self.tokens_out).as_str())?;
        }
        if self.cache_read_in != 0 {
            struct_ser.serialize_field("cacheReadIn", ToString::to_string(&self.cache_read_in).as_str())?;
        }
        if let Some(v) = self.cost_usd.as_ref() {
            struct_ser.serialize_field("costUsd", v)?;
        }
        if let Some(v) = self.context.as_ref() {
            struct_ser.serialize_field("context", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for AiDriveUsage {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "model",
            "tokens_in",
            "tokensIn",
            "tokens_out",
            "tokensOut",
            "cache_read_in",
            "cacheReadIn",
            "cost_usd",
            "costUsd",
            "context",
        ];

        enum GeneratedField {
            Model,
            TokensIn,
            TokensOut,
            CacheReadIn,
            CostUsd,
            Context,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "model" => Ok(GeneratedField::Model),
                            "tokensIn" | "tokens_in" => Ok(GeneratedField::TokensIn),
                            "tokensOut" | "tokens_out" => Ok(GeneratedField::TokensOut),
                            "cacheReadIn" | "cache_read_in" => Ok(GeneratedField::CacheReadIn),
                            "costUsd" | "cost_usd" => Ok(GeneratedField::CostUsd),
                            "context" => Ok(GeneratedField::Context),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = AiDriveUsage;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.AiDriveUsage")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<AiDriveUsage, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut model__ = None;
                let mut tokens_in__ = None;
                let mut tokens_out__ = None;
                let mut cache_read_in__ = None;
                let mut cost_usd__ = None;
                let mut context__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Model => {
                            if model__.is_some() {
                                return Err(serde::de::Error::duplicate_field("model"));
                            }
                            model__ = map_.next_value()?;
                        }
                        GeneratedField::TokensIn => {
                            if tokens_in__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokensIn"));
                            }
                            tokens_in__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::TokensOut => {
                            if tokens_out__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokensOut"));
                            }
                            tokens_out__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CacheReadIn => {
                            if cache_read_in__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cacheReadIn"));
                            }
                            cache_read_in__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CostUsd => {
                            if cost_usd__.is_some() {
                                return Err(serde::de::Error::duplicate_field("costUsd"));
                            }
                            cost_usd__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::Context => {
                            if context__.is_some() {
                                return Err(serde::de::Error::duplicate_field("context"));
                            }
                            context__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(AiDriveUsage {
                    model: model__,
                    tokens_in: tokens_in__.unwrap_or_default(),
                    tokens_out: tokens_out__.unwrap_or_default(),
                    cache_read_in: cache_read_in__.unwrap_or_default(),
                    cost_usd: cost_usd__,
                    context: context__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.AiDriveUsage", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Cancel {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.id != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Cancel", len)?;
        if self.id != 0 {
            struct_ser.serialize_field("id", ToString::to_string(&self.id).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Cancel {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
        ];

        enum GeneratedField {
            Id,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Cancel;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Cancel")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Cancel, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Cancel {
                    id: id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Cancel", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Capability {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.name.is_empty() {
            len += 1;
        }
        if !self.features.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Capability", len)?;
        if !self.name.is_empty() {
            struct_ser.serialize_field("name", &self.name)?;
        }
        if !self.features.is_empty() {
            struct_ser.serialize_field("features", &self.features)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Capability {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "name",
            "features",
        ];

        enum GeneratedField {
            Name,
            Features,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "name" => Ok(GeneratedField::Name),
                            "features" => Ok(GeneratedField::Features),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Capability;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Capability")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Capability, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut name__ = None;
                let mut features__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Name => {
                            if name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("name"));
                            }
                            name__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Features => {
                            if features__.is_some() {
                                return Err(serde::de::Error::duplicate_field("features"));
                            }
                            features__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Capability {
                    name: name__.unwrap_or_default(),
                    features: features__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Capability", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for CountItem {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.seq != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.CountItem", len)?;
        if self.seq != 0 {
            struct_ser.serialize_field("seq", ToString::to_string(&self.seq).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for CountItem {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "seq",
        ];

        enum GeneratedField {
            Seq,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "seq" => Ok(GeneratedField::Seq),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = CountItem;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.CountItem")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<CountItem, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut seq__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Seq => {
                            if seq__.is_some() {
                                return Err(serde::de::Error::duplicate_field("seq"));
                            }
                            seq__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(CountItem {
                    seq: seq__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.CountItem", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for CountRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.count != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.CountRequest", len)?;
        if self.count != 0 {
            struct_ser.serialize_field("count", ToString::to_string(&self.count).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for CountRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "count",
        ];

        enum GeneratedField {
            Count,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "count" => Ok(GeneratedField::Count),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = CountRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.CountRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<CountRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut count__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Count => {
                            if count__.is_some() {
                                return Err(serde::de::Error::duplicate_field("count"));
                            }
                            count__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(CountRequest {
                    count: count__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.CountRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for CountResponse {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.sent != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.CountResponse", len)?;
        if self.sent != 0 {
            struct_ser.serialize_field("sent", ToString::to_string(&self.sent).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for CountResponse {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "sent",
        ];

        enum GeneratedField {
            Sent,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "sent" => Ok(GeneratedField::Sent),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = CountResponse;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.CountResponse")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<CountResponse, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut sent__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Sent => {
                            if sent__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sent"));
                            }
                            sent__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(CountResponse {
                    sent: sent__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.CountResponse", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for EchoRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.text.is_empty() {
            len += 1;
        }
        if !self.data.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.EchoRequest", len)?;
        if !self.text.is_empty() {
            struct_ser.serialize_field("text", &self.text)?;
        }
        if !self.data.is_empty() {
            struct_ser.serialize_field("data", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.data).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for EchoRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "text",
            "data",
        ];

        enum GeneratedField {
            Text,
            Data,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "text" => Ok(GeneratedField::Text),
                            "data" => Ok(GeneratedField::Data),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = EchoRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.EchoRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<EchoRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut text__ = None;
                let mut data__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Text => {
                            if text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("text"));
                            }
                            text__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Data => {
                            if data__.is_some() {
                                return Err(serde::de::Error::duplicate_field("data"));
                            }
                            data__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(EchoRequest {
                    text: text__.unwrap_or_default(),
                    data: data__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.EchoRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for EchoResponse {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.text.is_empty() {
            len += 1;
        }
        if !self.data.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.EchoResponse", len)?;
        if !self.text.is_empty() {
            struct_ser.serialize_field("text", &self.text)?;
        }
        if !self.data.is_empty() {
            struct_ser.serialize_field("data", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.data).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for EchoResponse {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "text",
            "data",
        ];

        enum GeneratedField {
            Text,
            Data,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "text" => Ok(GeneratedField::Text),
                            "data" => Ok(GeneratedField::Data),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = EchoResponse;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.EchoResponse")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<EchoResponse, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut text__ = None;
                let mut data__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Text => {
                            if text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("text"));
                            }
                            text__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Data => {
                            if data__.is_some() {
                                return Err(serde::de::Error::duplicate_field("data"));
                            }
                            data__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(EchoResponse {
                    text: text__.unwrap_or_default(),
                    data: data__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.EchoResponse", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Empty {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let len = 0;
        let struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Empty", len)?;
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Empty {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
        ];

        enum GeneratedField {
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, _value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                            Ok(GeneratedField::__SkipField__)
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Empty;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Empty")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Empty, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                while map_.next_key::<GeneratedField>()?.is_some() {
                    let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                }
                Ok(Empty {
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Empty", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for EnvironmentResponse {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.names.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.EnvironmentResponse", len)?;
        if !self.names.is_empty() {
            struct_ser.serialize_field("names", &self.names)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for EnvironmentResponse {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "names",
        ];

        enum GeneratedField {
            Names,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "names" => Ok(GeneratedField::Names),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = EnvironmentResponse;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.EnvironmentResponse")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<EnvironmentResponse, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut names__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Names => {
                            if names__.is_some() {
                                return Err(serde::de::Error::duplicate_field("names"));
                            }
                            names__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(EnvironmentResponse {
                    names: names__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.EnvironmentResponse", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for ExitRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.status != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.ExitRequest", len)?;
        if self.status != 0 {
            struct_ser.serialize_field("status", &self.status)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for ExitRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "status",
        ];

        enum GeneratedField {
            Status,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "status" => Ok(GeneratedField::Status),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = ExitRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.ExitRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<ExitRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut status__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Status => {
                            if status__.is_some() {
                                return Err(serde::de::Error::duplicate_field("status"));
                            }
                            status__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(ExitRequest {
                    status: status__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.ExitRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for FailRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.error.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.FailRequest", len)?;
        if let Some(v) = self.error.as_ref() {
            struct_ser.serialize_field("error", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for FailRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "error",
        ];

        enum GeneratedField {
            Error,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "error" => Ok(GeneratedField::Error),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = FailRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.FailRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<FailRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut error__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Error => {
                            if error__.is_some() {
                                return Err(serde::de::Error::duplicate_field("error"));
                            }
                            error__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(FailRequest {
                    error: error__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.FailRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Frame {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.kind.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Frame", len)?;
        if let Some(v) = self.kind.as_ref() {
            match v {
                frame::Kind::Request(v) => {
                    struct_ser.serialize_field("request", v)?;
                }
                frame::Kind::Response(v) => {
                    struct_ser.serialize_field("response", v)?;
                }
                frame::Kind::StreamItem(v) => {
                    struct_ser.serialize_field("streamItem", v)?;
                }
                frame::Kind::Cancel(v) => {
                    struct_ser.serialize_field("cancel", v)?;
                }
                frame::Kind::Log(v) => {
                    struct_ser.serialize_field("log", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Frame {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "request",
            "response",
            "stream_item",
            "streamItem",
            "cancel",
            "log",
        ];

        enum GeneratedField {
            Request,
            Response,
            StreamItem,
            Cancel,
            Log,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "request" => Ok(GeneratedField::Request),
                            "response" => Ok(GeneratedField::Response),
                            "streamItem" | "stream_item" => Ok(GeneratedField::StreamItem),
                            "cancel" => Ok(GeneratedField::Cancel),
                            "log" => Ok(GeneratedField::Log),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Frame;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Frame")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Frame, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut kind__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Request => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("request"));
                            }
                            kind__ = map_.next_value::<::std::option::Option<_>>()?.map(frame::Kind::Request)
;
                        }
                        GeneratedField::Response => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("response"));
                            }
                            kind__ = map_.next_value::<::std::option::Option<_>>()?.map(frame::Kind::Response)
;
                        }
                        GeneratedField::StreamItem => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("streamItem"));
                            }
                            kind__ = map_.next_value::<::std::option::Option<_>>()?.map(frame::Kind::StreamItem)
;
                        }
                        GeneratedField::Cancel => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cancel"));
                            }
                            kind__ = map_.next_value::<::std::option::Option<_>>()?.map(frame::Kind::Cancel)
;
                        }
                        GeneratedField::Log => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("log"));
                            }
                            kind__ = map_.next_value::<::std::option::Option<_>>()?.map(frame::Kind::Log)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Frame {
                    kind: kind__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Frame", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Hello {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.protocol_versions.is_empty() {
            len += 1;
        }
        if !self.transports.is_empty() {
            len += 1;
        }
        if self.host.is_some() {
            len += 1;
        }
        if !self.plugin_id.is_empty() {
            len += 1;
        }
        if !self.data_dir.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Hello", len)?;
        if !self.protocol_versions.is_empty() {
            struct_ser.serialize_field("protocolVersions", &self.protocol_versions)?;
        }
        if !self.transports.is_empty() {
            struct_ser.serialize_field("transports", &self.transports)?;
        }
        if let Some(v) = self.host.as_ref() {
            struct_ser.serialize_field("host", v)?;
        }
        if !self.plugin_id.is_empty() {
            struct_ser.serialize_field("pluginId", &self.plugin_id)?;
        }
        if !self.data_dir.is_empty() {
            struct_ser.serialize_field("dataDir", &self.data_dir)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Hello {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "protocol_versions",
            "protocolVersions",
            "transports",
            "host",
            "plugin_id",
            "pluginId",
            "data_dir",
            "dataDir",
        ];

        enum GeneratedField {
            ProtocolVersions,
            Transports,
            Host,
            PluginId,
            DataDir,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "protocolVersions" | "protocol_versions" => Ok(GeneratedField::ProtocolVersions),
                            "transports" => Ok(GeneratedField::Transports),
                            "host" => Ok(GeneratedField::Host),
                            "pluginId" | "plugin_id" => Ok(GeneratedField::PluginId),
                            "dataDir" | "data_dir" => Ok(GeneratedField::DataDir),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Hello;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Hello")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Hello, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut protocol_versions__ = None;
                let mut transports__ = None;
                let mut host__ = None;
                let mut plugin_id__ = None;
                let mut data_dir__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ProtocolVersions => {
                            if protocol_versions__.is_some() {
                                return Err(serde::de::Error::duplicate_field("protocolVersions"));
                            }
                            protocol_versions__ =
                                Some(map_.next_value::<Vec<::pbjson::private::NumberDeserialize<_>>>()?
                                    .into_iter().map(|x| x.0).collect())
                            ;
                        }
                        GeneratedField::Transports => {
                            if transports__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transports"));
                            }
                            transports__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Host => {
                            if host__.is_some() {
                                return Err(serde::de::Error::duplicate_field("host"));
                            }
                            host__ = map_.next_value()?;
                        }
                        GeneratedField::PluginId => {
                            if plugin_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("pluginId"));
                            }
                            plugin_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::DataDir => {
                            if data_dir__.is_some() {
                                return Err(serde::de::Error::duplicate_field("dataDir"));
                            }
                            data_dir__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Hello {
                    protocol_versions: protocol_versions__.unwrap_or_default(),
                    transports: transports__.unwrap_or_default(),
                    host: host__,
                    plugin_id: plugin_id__.unwrap_or_default(),
                    data_dir: data_dir__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Hello", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for HelloAck {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.protocol_version != 0 {
            len += 1;
        }
        if !self.transport.is_empty() {
            len += 1;
        }
        if self.plugin.is_some() {
            len += 1;
        }
        if !self.capabilities.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.HelloAck", len)?;
        if self.protocol_version != 0 {
            struct_ser.serialize_field("protocolVersion", &self.protocol_version)?;
        }
        if !self.transport.is_empty() {
            struct_ser.serialize_field("transport", &self.transport)?;
        }
        if let Some(v) = self.plugin.as_ref() {
            struct_ser.serialize_field("plugin", v)?;
        }
        if !self.capabilities.is_empty() {
            struct_ser.serialize_field("capabilities", &self.capabilities)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for HelloAck {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "protocol_version",
            "protocolVersion",
            "transport",
            "plugin",
            "capabilities",
        ];

        enum GeneratedField {
            ProtocolVersion,
            Transport,
            Plugin,
            Capabilities,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "protocolVersion" | "protocol_version" => Ok(GeneratedField::ProtocolVersion),
                            "transport" => Ok(GeneratedField::Transport),
                            "plugin" => Ok(GeneratedField::Plugin),
                            "capabilities" => Ok(GeneratedField::Capabilities),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = HelloAck;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.HelloAck")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<HelloAck, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut protocol_version__ = None;
                let mut transport__ = None;
                let mut plugin__ = None;
                let mut capabilities__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ProtocolVersion => {
                            if protocol_version__.is_some() {
                                return Err(serde::de::Error::duplicate_field("protocolVersion"));
                            }
                            protocol_version__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Transport => {
                            if transport__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transport"));
                            }
                            transport__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Plugin => {
                            if plugin__.is_some() {
                                return Err(serde::de::Error::duplicate_field("plugin"));
                            }
                            plugin__ = map_.next_value()?;
                        }
                        GeneratedField::Capabilities => {
                            if capabilities__.is_some() {
                                return Err(serde::de::Error::duplicate_field("capabilities"));
                            }
                            capabilities__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(HelloAck {
                    protocol_version: protocol_version__.unwrap_or_default(),
                    transport: transport__.unwrap_or_default(),
                    plugin: plugin__,
                    capabilities: capabilities__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.HelloAck", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for HostInfo {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.name.is_empty() {
            len += 1;
        }
        if !self.version.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.HostInfo", len)?;
        if !self.name.is_empty() {
            struct_ser.serialize_field("name", &self.name)?;
        }
        if !self.version.is_empty() {
            struct_ser.serialize_field("version", &self.version)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for HostInfo {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "name",
            "version",
        ];

        enum GeneratedField {
            Name,
            Version,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "name" => Ok(GeneratedField::Name),
                            "version" => Ok(GeneratedField::Version),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = HostInfo;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.HostInfo")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<HostInfo, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut name__ = None;
                let mut version__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Name => {
                            if name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("name"));
                            }
                            name__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Version => {
                            if version__.is_some() {
                                return Err(serde::de::Error::duplicate_field("version"));
                            }
                            version__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(HostInfo {
                    name: name__.unwrap_or_default(),
                    version: version__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.HostInfo", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for HostProgressRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.request_id != 0 {
            len += 1;
        }
        if self.completed != 0 {
            len += 1;
        }
        if self.total.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.HostProgressRequest", len)?;
        if self.request_id != 0 {
            struct_ser.serialize_field("requestId", ToString::to_string(&self.request_id).as_str())?;
        }
        if self.completed != 0 {
            struct_ser.serialize_field("completed", ToString::to_string(&self.completed).as_str())?;
        }
        if let Some(v) = self.total.as_ref() {
            struct_ser.serialize_field("total", ToString::to_string(&v).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for HostProgressRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "request_id",
            "requestId",
            "completed",
            "total",
        ];

        enum GeneratedField {
            RequestId,
            Completed,
            Total,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "requestId" | "request_id" => Ok(GeneratedField::RequestId),
                            "completed" => Ok(GeneratedField::Completed),
                            "total" => Ok(GeneratedField::Total),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = HostProgressRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.HostProgressRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<HostProgressRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut request_id__ = None;
                let mut completed__ = None;
                let mut total__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::RequestId => {
                            if request_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("requestId"));
                            }
                            request_id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Completed => {
                            if completed__.is_some() {
                                return Err(serde::de::Error::duplicate_field("completed"));
                            }
                            completed__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Total => {
                            if total__.is_some() {
                                return Err(serde::de::Error::duplicate_field("total"));
                            }
                            total__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(HostProgressRequest {
                    request_id: request_id__.unwrap_or_default(),
                    completed: completed__.unwrap_or_default(),
                    total: total__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.HostProgressRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for HostStoreCredentialRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.key.is_empty() {
            len += 1;
        }
        if !self.value.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.HostStoreCredentialRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.key.is_empty() {
            struct_ser.serialize_field("key", &self.key)?;
        }
        if !self.value.is_empty() {
            struct_ser.serialize_field("value", &self.value)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for HostStoreCredentialRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "key",
            "value",
        ];

        enum GeneratedField {
            ConnectionId,
            Key,
            Value,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "key" => Ok(GeneratedField::Key),
                            "value" => Ok(GeneratedField::Value),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = HostStoreCredentialRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.HostStoreCredentialRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<HostStoreCredentialRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut key__ = None;
                let mut value__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Key => {
                            if key__.is_some() {
                                return Err(serde::de::Error::duplicate_field("key"));
                            }
                            key__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Value => {
                            if value__.is_some() {
                                return Err(serde::de::Error::duplicate_field("value"));
                            }
                            value__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(HostStoreCredentialRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    key: key__.unwrap_or_default(),
                    value: value__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.HostStoreCredentialRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Log {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.level.is_empty() {
            len += 1;
        }
        if !self.message.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Log", len)?;
        if !self.level.is_empty() {
            struct_ser.serialize_field("level", &self.level)?;
        }
        if !self.message.is_empty() {
            struct_ser.serialize_field("message", &self.message)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Log {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "level",
            "message",
        ];

        enum GeneratedField {
            Level,
            Message,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "level" => Ok(GeneratedField::Level),
                            "message" => Ok(GeneratedField::Message),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Log;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Log")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Log, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut level__ = None;
                let mut message__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Level => {
                            if level__.is_some() {
                                return Err(serde::de::Error::duplicate_field("level"));
                            }
                            level__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Log {
                    level: level__.unwrap_or_default(),
                    message: message__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Log", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierAttachment {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.name.is_empty() {
            len += 1;
        }
        if !self.content_type.is_empty() {
            len += 1;
        }
        if !self.data.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierAttachment", len)?;
        if !self.name.is_empty() {
            struct_ser.serialize_field("name", &self.name)?;
        }
        if !self.content_type.is_empty() {
            struct_ser.serialize_field("contentType", &self.content_type)?;
        }
        if !self.data.is_empty() {
            struct_ser.serialize_field("data", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.data).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierAttachment {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "name",
            "content_type",
            "contentType",
            "data",
        ];

        enum GeneratedField {
            Name,
            ContentType,
            Data,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "name" => Ok(GeneratedField::Name),
                            "contentType" | "content_type" => Ok(GeneratedField::ContentType),
                            "data" => Ok(GeneratedField::Data),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierAttachment;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierAttachment")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierAttachment, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut name__ = None;
                let mut content_type__ = None;
                let mut data__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Name => {
                            if name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("name"));
                            }
                            name__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ContentType => {
                            if content_type__.is_some() {
                                return Err(serde::de::Error::duplicate_field("contentType"));
                            }
                            content_type__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Data => {
                            if data__.is_some() {
                                return Err(serde::de::Error::duplicate_field("data"));
                            }
                            data__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierAttachment {
                    name: name__.unwrap_or_default(),
                    content_type: content_type__.unwrap_or_default(),
                    data: data__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierAttachment", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierAttachmentLimits {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.max_count != 0 {
            len += 1;
        }
        if self.max_bytes != 0 {
            len += 1;
        }
        if self.max_total_bytes != 0 {
            len += 1;
        }
        if self.images_only {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierAttachmentLimits", len)?;
        if self.max_count != 0 {
            struct_ser.serialize_field("maxCount", ToString::to_string(&self.max_count).as_str())?;
        }
        if self.max_bytes != 0 {
            struct_ser.serialize_field("maxBytes", ToString::to_string(&self.max_bytes).as_str())?;
        }
        if self.max_total_bytes != 0 {
            struct_ser.serialize_field("maxTotalBytes", ToString::to_string(&self.max_total_bytes).as_str())?;
        }
        if self.images_only {
            struct_ser.serialize_field("imagesOnly", &self.images_only)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierAttachmentLimits {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "max_count",
            "maxCount",
            "max_bytes",
            "maxBytes",
            "max_total_bytes",
            "maxTotalBytes",
            "images_only",
            "imagesOnly",
        ];

        enum GeneratedField {
            MaxCount,
            MaxBytes,
            MaxTotalBytes,
            ImagesOnly,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "maxCount" | "max_count" => Ok(GeneratedField::MaxCount),
                            "maxBytes" | "max_bytes" => Ok(GeneratedField::MaxBytes),
                            "maxTotalBytes" | "max_total_bytes" => Ok(GeneratedField::MaxTotalBytes),
                            "imagesOnly" | "images_only" => Ok(GeneratedField::ImagesOnly),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierAttachmentLimits;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierAttachmentLimits")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierAttachmentLimits, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut max_count__ = None;
                let mut max_bytes__ = None;
                let mut max_total_bytes__ = None;
                let mut images_only__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::MaxCount => {
                            if max_count__.is_some() {
                                return Err(serde::de::Error::duplicate_field("maxCount"));
                            }
                            max_count__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::MaxBytes => {
                            if max_bytes__.is_some() {
                                return Err(serde::de::Error::duplicate_field("maxBytes"));
                            }
                            max_bytes__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::MaxTotalBytes => {
                            if max_total_bytes__.is_some() {
                                return Err(serde::de::Error::duplicate_field("maxTotalBytes"));
                            }
                            max_total_bytes__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::ImagesOnly => {
                            if images_only__.is_some() {
                                return Err(serde::de::Error::duplicate_field("imagesOnly"));
                            }
                            images_only__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierAttachmentLimits {
                    max_count: max_count__.unwrap_or_default(),
                    max_bytes: max_bytes__.unwrap_or_default(),
                    max_total_bytes: max_total_bytes__.unwrap_or_default(),
                    images_only: images_only__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierAttachmentLimits", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierCapabilities {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.formats.is_empty() {
            len += 1;
        }
        if self.max_title_bytes != 0 {
            len += 1;
        }
        if self.max_body_bytes != 0 {
            len += 1;
        }
        if self.attachments.is_some() {
            len += 1;
        }
        if self.priority {
            len += 1;
        }
        if self.click_url {
            len += 1;
        }
        if self.audio {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierCapabilities", len)?;
        if !self.formats.is_empty() {
            struct_ser.serialize_field("formats", &self.formats)?;
        }
        if self.max_title_bytes != 0 {
            struct_ser.serialize_field("maxTitleBytes", ToString::to_string(&self.max_title_bytes).as_str())?;
        }
        if self.max_body_bytes != 0 {
            struct_ser.serialize_field("maxBodyBytes", ToString::to_string(&self.max_body_bytes).as_str())?;
        }
        if let Some(v) = self.attachments.as_ref() {
            struct_ser.serialize_field("attachments", v)?;
        }
        if self.priority {
            struct_ser.serialize_field("priority", &self.priority)?;
        }
        if self.click_url {
            struct_ser.serialize_field("clickUrl", &self.click_url)?;
        }
        if self.audio {
            struct_ser.serialize_field("audio", &self.audio)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierCapabilities {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "formats",
            "max_title_bytes",
            "maxTitleBytes",
            "max_body_bytes",
            "maxBodyBytes",
            "attachments",
            "priority",
            "click_url",
            "clickUrl",
            "audio",
        ];

        enum GeneratedField {
            Formats,
            MaxTitleBytes,
            MaxBodyBytes,
            Attachments,
            Priority,
            ClickUrl,
            Audio,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "formats" => Ok(GeneratedField::Formats),
                            "maxTitleBytes" | "max_title_bytes" => Ok(GeneratedField::MaxTitleBytes),
                            "maxBodyBytes" | "max_body_bytes" => Ok(GeneratedField::MaxBodyBytes),
                            "attachments" => Ok(GeneratedField::Attachments),
                            "priority" => Ok(GeneratedField::Priority),
                            "clickUrl" | "click_url" => Ok(GeneratedField::ClickUrl),
                            "audio" => Ok(GeneratedField::Audio),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierCapabilities;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierCapabilities")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierCapabilities, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut formats__ = None;
                let mut max_title_bytes__ = None;
                let mut max_body_bytes__ = None;
                let mut attachments__ = None;
                let mut priority__ = None;
                let mut click_url__ = None;
                let mut audio__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Formats => {
                            if formats__.is_some() {
                                return Err(serde::de::Error::duplicate_field("formats"));
                            }
                            formats__ = Some(map_.next_value()?);
                        }
                        GeneratedField::MaxTitleBytes => {
                            if max_title_bytes__.is_some() {
                                return Err(serde::de::Error::duplicate_field("maxTitleBytes"));
                            }
                            max_title_bytes__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::MaxBodyBytes => {
                            if max_body_bytes__.is_some() {
                                return Err(serde::de::Error::duplicate_field("maxBodyBytes"));
                            }
                            max_body_bytes__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Attachments => {
                            if attachments__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachments"));
                            }
                            attachments__ = map_.next_value()?;
                        }
                        GeneratedField::Priority => {
                            if priority__.is_some() {
                                return Err(serde::de::Error::duplicate_field("priority"));
                            }
                            priority__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ClickUrl => {
                            if click_url__.is_some() {
                                return Err(serde::de::Error::duplicate_field("clickUrl"));
                            }
                            click_url__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Audio => {
                            if audio__.is_some() {
                                return Err(serde::de::Error::duplicate_field("audio"));
                            }
                            audio__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierCapabilities {
                    formats: formats__.unwrap_or_default(),
                    max_title_bytes: max_title_bytes__.unwrap_or_default(),
                    max_body_bytes: max_body_bytes__.unwrap_or_default(),
                    attachments: attachments__,
                    priority: priority__.unwrap_or_default(),
                    click_url: click_url__.unwrap_or_default(),
                    audio: audio__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierCapabilities", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierDeliverReply {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.message_id.is_some() {
            len += 1;
        }
        if self.failure.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierDeliverReply", len)?;
        if let Some(v) = self.message_id.as_ref() {
            struct_ser.serialize_field("messageId", v)?;
        }
        if let Some(v) = self.failure.as_ref() {
            struct_ser.serialize_field("failure", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierDeliverReply {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "message_id",
            "messageId",
            "failure",
        ];

        enum GeneratedField {
            MessageId,
            Failure,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "messageId" | "message_id" => Ok(GeneratedField::MessageId),
                            "failure" => Ok(GeneratedField::Failure),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierDeliverReply;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierDeliverReply")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierDeliverReply, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut message_id__ = None;
                let mut failure__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::MessageId => {
                            if message_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("messageId"));
                            }
                            message_id__ = map_.next_value()?;
                        }
                        GeneratedField::Failure => {
                            if failure__.is_some() {
                                return Err(serde::de::Error::duplicate_field("failure"));
                            }
                            failure__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierDeliverReply {
                    message_id: message_id__,
                    failure: failure__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierDeliverReply", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierDeliverRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.notifier_id.is_empty() {
            len += 1;
        }
        if !self.channel_id.is_empty() {
            len += 1;
        }
        if !self.settings.is_empty() {
            len += 1;
        }
        if self.message.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierDeliverRequest", len)?;
        if !self.notifier_id.is_empty() {
            struct_ser.serialize_field("notifierId", &self.notifier_id)?;
        }
        if !self.channel_id.is_empty() {
            struct_ser.serialize_field("channelId", &self.channel_id)?;
        }
        if !self.settings.is_empty() {
            struct_ser.serialize_field("settings", &self.settings)?;
        }
        if let Some(v) = self.message.as_ref() {
            struct_ser.serialize_field("message", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierDeliverRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "notifier_id",
            "notifierId",
            "channel_id",
            "channelId",
            "settings",
            "message",
        ];

        enum GeneratedField {
            NotifierId,
            ChannelId,
            Settings,
            Message,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "notifierId" | "notifier_id" => Ok(GeneratedField::NotifierId),
                            "channelId" | "channel_id" => Ok(GeneratedField::ChannelId),
                            "settings" => Ok(GeneratedField::Settings),
                            "message" => Ok(GeneratedField::Message),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierDeliverRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierDeliverRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierDeliverRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut notifier_id__ = None;
                let mut channel_id__ = None;
                let mut settings__ = None;
                let mut message__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::NotifierId => {
                            if notifier_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("notifierId"));
                            }
                            notifier_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ChannelId => {
                            if channel_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("channelId"));
                            }
                            channel_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Settings => {
                            if settings__.is_some() {
                                return Err(serde::de::Error::duplicate_field("settings"));
                            }
                            settings__ = Some(
                                map_.next_value::<std::collections::HashMap<_, _>>()?
                            );
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierDeliverRequest {
                    notifier_id: notifier_id__.unwrap_or_default(),
                    channel_id: channel_id__.unwrap_or_default(),
                    settings: settings__.unwrap_or_default(),
                    message: message__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierDeliverRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierDeliveryFailure {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.message.is_empty() {
            len += 1;
        }
        if self.retryable {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierDeliveryFailure", len)?;
        if !self.message.is_empty() {
            struct_ser.serialize_field("message", &self.message)?;
        }
        if self.retryable {
            struct_ser.serialize_field("retryable", &self.retryable)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierDeliveryFailure {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "message",
            "retryable",
        ];

        enum GeneratedField {
            Message,
            Retryable,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "message" => Ok(GeneratedField::Message),
                            "retryable" => Ok(GeneratedField::Retryable),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierDeliveryFailure;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierDeliveryFailure")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierDeliveryFailure, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut message__ = None;
                let mut retryable__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Retryable => {
                            if retryable__.is_some() {
                                return Err(serde::de::Error::duplicate_field("retryable"));
                            }
                            retryable__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierDeliveryFailure {
                    message: message__.unwrap_or_default(),
                    retryable: retryable__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierDeliveryFailure", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierDescribeReply {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.notifiers.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierDescribeReply", len)?;
        if !self.notifiers.is_empty() {
            struct_ser.serialize_field("notifiers", &self.notifiers)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierDescribeReply {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "notifiers",
        ];

        enum GeneratedField {
            Notifiers,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "notifiers" => Ok(GeneratedField::Notifiers),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierDescribeReply;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierDescribeReply")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierDescribeReply, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut notifiers__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Notifiers => {
                            if notifiers__.is_some() {
                                return Err(serde::de::Error::duplicate_field("notifiers"));
                            }
                            notifiers__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierDescribeReply {
                    notifiers: notifiers__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierDescribeReply", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierDescription {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.id.is_empty() {
            len += 1;
        }
        if !self.display_name.is_empty() {
            len += 1;
        }
        if !self.description.is_empty() {
            len += 1;
        }
        if self.capabilities.is_some() {
            len += 1;
        }
        if !self.settings.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierDescription", len)?;
        if !self.id.is_empty() {
            struct_ser.serialize_field("id", &self.id)?;
        }
        if !self.display_name.is_empty() {
            struct_ser.serialize_field("displayName", &self.display_name)?;
        }
        if !self.description.is_empty() {
            struct_ser.serialize_field("description", &self.description)?;
        }
        if let Some(v) = self.capabilities.as_ref() {
            struct_ser.serialize_field("capabilities", v)?;
        }
        if !self.settings.is_empty() {
            struct_ser.serialize_field("settings", &self.settings)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierDescription {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "display_name",
            "displayName",
            "description",
            "capabilities",
            "settings",
        ];

        enum GeneratedField {
            Id,
            DisplayName,
            Description,
            Capabilities,
            Settings,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "displayName" | "display_name" => Ok(GeneratedField::DisplayName),
                            "description" => Ok(GeneratedField::Description),
                            "capabilities" => Ok(GeneratedField::Capabilities),
                            "settings" => Ok(GeneratedField::Settings),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierDescription;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierDescription")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierDescription, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut display_name__ = None;
                let mut description__ = None;
                let mut capabilities__ = None;
                let mut settings__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::DisplayName => {
                            if display_name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("displayName"));
                            }
                            display_name__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Description => {
                            if description__.is_some() {
                                return Err(serde::de::Error::duplicate_field("description"));
                            }
                            description__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Capabilities => {
                            if capabilities__.is_some() {
                                return Err(serde::de::Error::duplicate_field("capabilities"));
                            }
                            capabilities__ = map_.next_value()?;
                        }
                        GeneratedField::Settings => {
                            if settings__.is_some() {
                                return Err(serde::de::Error::duplicate_field("settings"));
                            }
                            settings__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierDescription {
                    id: id__.unwrap_or_default(),
                    display_name: display_name__.unwrap_or_default(),
                    description: description__.unwrap_or_default(),
                    capabilities: capabilities__,
                    settings: settings__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierDescription", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierMessage {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.event.is_empty() {
            len += 1;
        }
        if !self.severity.is_empty() {
            len += 1;
        }
        if self.title.is_some() {
            len += 1;
        }
        if !self.body.is_empty() {
            len += 1;
        }
        if !self.format.is_empty() {
            len += 1;
        }
        if self.plain_alternative.is_some() {
            len += 1;
        }
        if self.url.is_some() {
            len += 1;
        }
        if !self.attachments.is_empty() {
            len += 1;
        }
        if self.project.is_some() {
            len += 1;
        }
        if self.project_name.is_some() {
            len += 1;
        }
        if self.ticket.is_some() {
            len += 1;
        }
        if self.truncated {
            len += 1;
        }
        if self.omitted_attachments != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierMessage", len)?;
        if !self.event.is_empty() {
            struct_ser.serialize_field("event", &self.event)?;
        }
        if !self.severity.is_empty() {
            struct_ser.serialize_field("severity", &self.severity)?;
        }
        if let Some(v) = self.title.as_ref() {
            struct_ser.serialize_field("title", v)?;
        }
        if !self.body.is_empty() {
            struct_ser.serialize_field("body", &self.body)?;
        }
        if !self.format.is_empty() {
            struct_ser.serialize_field("format", &self.format)?;
        }
        if let Some(v) = self.plain_alternative.as_ref() {
            struct_ser.serialize_field("plainAlternative", v)?;
        }
        if let Some(v) = self.url.as_ref() {
            struct_ser.serialize_field("url", v)?;
        }
        if !self.attachments.is_empty() {
            struct_ser.serialize_field("attachments", &self.attachments)?;
        }
        if let Some(v) = self.project.as_ref() {
            struct_ser.serialize_field("project", v)?;
        }
        if let Some(v) = self.project_name.as_ref() {
            struct_ser.serialize_field("projectName", v)?;
        }
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if self.truncated {
            struct_ser.serialize_field("truncated", &self.truncated)?;
        }
        if self.omitted_attachments != 0 {
            struct_ser.serialize_field("omittedAttachments", ToString::to_string(&self.omitted_attachments).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierMessage {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "event",
            "severity",
            "title",
            "body",
            "format",
            "plain_alternative",
            "plainAlternative",
            "url",
            "attachments",
            "project",
            "project_name",
            "projectName",
            "ticket",
            "truncated",
            "omitted_attachments",
            "omittedAttachments",
        ];

        enum GeneratedField {
            Event,
            Severity,
            Title,
            Body,
            Format,
            PlainAlternative,
            Url,
            Attachments,
            Project,
            ProjectName,
            Ticket,
            Truncated,
            OmittedAttachments,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "event" => Ok(GeneratedField::Event),
                            "severity" => Ok(GeneratedField::Severity),
                            "title" => Ok(GeneratedField::Title),
                            "body" => Ok(GeneratedField::Body),
                            "format" => Ok(GeneratedField::Format),
                            "plainAlternative" | "plain_alternative" => Ok(GeneratedField::PlainAlternative),
                            "url" => Ok(GeneratedField::Url),
                            "attachments" => Ok(GeneratedField::Attachments),
                            "project" => Ok(GeneratedField::Project),
                            "projectName" | "project_name" => Ok(GeneratedField::ProjectName),
                            "ticket" => Ok(GeneratedField::Ticket),
                            "truncated" => Ok(GeneratedField::Truncated),
                            "omittedAttachments" | "omitted_attachments" => Ok(GeneratedField::OmittedAttachments),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierMessage;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierMessage")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierMessage, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut event__ = None;
                let mut severity__ = None;
                let mut title__ = None;
                let mut body__ = None;
                let mut format__ = None;
                let mut plain_alternative__ = None;
                let mut url__ = None;
                let mut attachments__ = None;
                let mut project__ = None;
                let mut project_name__ = None;
                let mut ticket__ = None;
                let mut truncated__ = None;
                let mut omitted_attachments__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Event => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("event"));
                            }
                            event__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Severity => {
                            if severity__.is_some() {
                                return Err(serde::de::Error::duplicate_field("severity"));
                            }
                            severity__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Title => {
                            if title__.is_some() {
                                return Err(serde::de::Error::duplicate_field("title"));
                            }
                            title__ = map_.next_value()?;
                        }
                        GeneratedField::Body => {
                            if body__.is_some() {
                                return Err(serde::de::Error::duplicate_field("body"));
                            }
                            body__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Format => {
                            if format__.is_some() {
                                return Err(serde::de::Error::duplicate_field("format"));
                            }
                            format__ = Some(map_.next_value()?);
                        }
                        GeneratedField::PlainAlternative => {
                            if plain_alternative__.is_some() {
                                return Err(serde::de::Error::duplicate_field("plainAlternative"));
                            }
                            plain_alternative__ = map_.next_value()?;
                        }
                        GeneratedField::Url => {
                            if url__.is_some() {
                                return Err(serde::de::Error::duplicate_field("url"));
                            }
                            url__ = map_.next_value()?;
                        }
                        GeneratedField::Attachments => {
                            if attachments__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachments"));
                            }
                            attachments__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Project => {
                            if project__.is_some() {
                                return Err(serde::de::Error::duplicate_field("project"));
                            }
                            project__ = map_.next_value()?;
                        }
                        GeneratedField::ProjectName => {
                            if project_name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("projectName"));
                            }
                            project_name__ = map_.next_value()?;
                        }
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Truncated => {
                            if truncated__.is_some() {
                                return Err(serde::de::Error::duplicate_field("truncated"));
                            }
                            truncated__ = Some(map_.next_value()?);
                        }
                        GeneratedField::OmittedAttachments => {
                            if omitted_attachments__.is_some() {
                                return Err(serde::de::Error::duplicate_field("omittedAttachments"));
                            }
                            omitted_attachments__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierMessage {
                    event: event__.unwrap_or_default(),
                    severity: severity__.unwrap_or_default(),
                    title: title__,
                    body: body__.unwrap_or_default(),
                    format: format__.unwrap_or_default(),
                    plain_alternative: plain_alternative__,
                    url: url__,
                    attachments: attachments__.unwrap_or_default(),
                    project: project__,
                    project_name: project_name__,
                    ticket: ticket__,
                    truncated: truncated__.unwrap_or_default(),
                    omitted_attachments: omitted_attachments__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierMessage", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierSettingField {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.key.is_empty() {
            len += 1;
        }
        if !self.label.is_empty() {
            len += 1;
        }
        if !self.kind.is_empty() {
            len += 1;
        }
        if !self.choices.is_empty() {
            len += 1;
        }
        if self.required {
            len += 1;
        }
        if self.default_json.is_some() {
            len += 1;
        }
        if self.help.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierSettingField", len)?;
        if !self.key.is_empty() {
            struct_ser.serialize_field("key", &self.key)?;
        }
        if !self.label.is_empty() {
            struct_ser.serialize_field("label", &self.label)?;
        }
        if !self.kind.is_empty() {
            struct_ser.serialize_field("kind", &self.kind)?;
        }
        if !self.choices.is_empty() {
            struct_ser.serialize_field("choices", &self.choices)?;
        }
        if self.required {
            struct_ser.serialize_field("required", &self.required)?;
        }
        if let Some(v) = self.default_json.as_ref() {
            struct_ser.serialize_field("defaultJson", v)?;
        }
        if let Some(v) = self.help.as_ref() {
            struct_ser.serialize_field("help", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierSettingField {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "key",
            "label",
            "kind",
            "choices",
            "required",
            "default_json",
            "defaultJson",
            "help",
        ];

        enum GeneratedField {
            Key,
            Label,
            Kind,
            Choices,
            Required,
            DefaultJson,
            Help,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "key" => Ok(GeneratedField::Key),
                            "label" => Ok(GeneratedField::Label),
                            "kind" => Ok(GeneratedField::Kind),
                            "choices" => Ok(GeneratedField::Choices),
                            "required" => Ok(GeneratedField::Required),
                            "defaultJson" | "default_json" => Ok(GeneratedField::DefaultJson),
                            "help" => Ok(GeneratedField::Help),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierSettingField;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierSettingField")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierSettingField, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut key__ = None;
                let mut label__ = None;
                let mut kind__ = None;
                let mut choices__ = None;
                let mut required__ = None;
                let mut default_json__ = None;
                let mut help__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Key => {
                            if key__.is_some() {
                                return Err(serde::de::Error::duplicate_field("key"));
                            }
                            key__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Label => {
                            if label__.is_some() {
                                return Err(serde::de::Error::duplicate_field("label"));
                            }
                            label__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Choices => {
                            if choices__.is_some() {
                                return Err(serde::de::Error::duplicate_field("choices"));
                            }
                            choices__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Required => {
                            if required__.is_some() {
                                return Err(serde::de::Error::duplicate_field("required"));
                            }
                            required__ = Some(map_.next_value()?);
                        }
                        GeneratedField::DefaultJson => {
                            if default_json__.is_some() {
                                return Err(serde::de::Error::duplicate_field("defaultJson"));
                            }
                            default_json__ = map_.next_value()?;
                        }
                        GeneratedField::Help => {
                            if help__.is_some() {
                                return Err(serde::de::Error::duplicate_field("help"));
                            }
                            help__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierSettingField {
                    key: key__.unwrap_or_default(),
                    label: label__.unwrap_or_default(),
                    kind: kind__.unwrap_or_default(),
                    choices: choices__.unwrap_or_default(),
                    required: required__.unwrap_or_default(),
                    default_json: default_json__,
                    help: help__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierSettingField", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierTicket {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.slug.is_empty() {
            len += 1;
        }
        if self.title.is_some() {
            len += 1;
        }
        if self.status.is_some() {
            len += 1;
        }
        if self.previous_status.is_some() {
            len += 1;
        }
        if self.category.is_some() {
            len += 1;
        }
        if self.priority.is_some() {
            len += 1;
        }
        if !self.tags.is_empty() {
            len += 1;
        }
        if !self.views.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierTicket", len)?;
        if !self.slug.is_empty() {
            struct_ser.serialize_field("slug", &self.slug)?;
        }
        if let Some(v) = self.title.as_ref() {
            struct_ser.serialize_field("title", v)?;
        }
        if let Some(v) = self.status.as_ref() {
            struct_ser.serialize_field("status", v)?;
        }
        if let Some(v) = self.previous_status.as_ref() {
            struct_ser.serialize_field("previousStatus", v)?;
        }
        if let Some(v) = self.category.as_ref() {
            struct_ser.serialize_field("category", v)?;
        }
        if let Some(v) = self.priority.as_ref() {
            struct_ser.serialize_field("priority", v)?;
        }
        if !self.tags.is_empty() {
            struct_ser.serialize_field("tags", &self.tags)?;
        }
        if !self.views.is_empty() {
            struct_ser.serialize_field("views", &self.views)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierTicket {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "slug",
            "title",
            "status",
            "previous_status",
            "previousStatus",
            "category",
            "priority",
            "tags",
            "views",
        ];

        enum GeneratedField {
            Slug,
            Title,
            Status,
            PreviousStatus,
            Category,
            Priority,
            Tags,
            Views,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "slug" => Ok(GeneratedField::Slug),
                            "title" => Ok(GeneratedField::Title),
                            "status" => Ok(GeneratedField::Status),
                            "previousStatus" | "previous_status" => Ok(GeneratedField::PreviousStatus),
                            "category" => Ok(GeneratedField::Category),
                            "priority" => Ok(GeneratedField::Priority),
                            "tags" => Ok(GeneratedField::Tags),
                            "views" => Ok(GeneratedField::Views),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierTicket;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierTicket")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierTicket, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut slug__ = None;
                let mut title__ = None;
                let mut status__ = None;
                let mut previous_status__ = None;
                let mut category__ = None;
                let mut priority__ = None;
                let mut tags__ = None;
                let mut views__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Slug => {
                            if slug__.is_some() {
                                return Err(serde::de::Error::duplicate_field("slug"));
                            }
                            slug__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Title => {
                            if title__.is_some() {
                                return Err(serde::de::Error::duplicate_field("title"));
                            }
                            title__ = map_.next_value()?;
                        }
                        GeneratedField::Status => {
                            if status__.is_some() {
                                return Err(serde::de::Error::duplicate_field("status"));
                            }
                            status__ = map_.next_value()?;
                        }
                        GeneratedField::PreviousStatus => {
                            if previous_status__.is_some() {
                                return Err(serde::de::Error::duplicate_field("previousStatus"));
                            }
                            previous_status__ = map_.next_value()?;
                        }
                        GeneratedField::Category => {
                            if category__.is_some() {
                                return Err(serde::de::Error::duplicate_field("category"));
                            }
                            category__ = map_.next_value()?;
                        }
                        GeneratedField::Priority => {
                            if priority__.is_some() {
                                return Err(serde::de::Error::duplicate_field("priority"));
                            }
                            priority__ = map_.next_value()?;
                        }
                        GeneratedField::Tags => {
                            if tags__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tags"));
                            }
                            tags__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Views => {
                            if views__.is_some() {
                                return Err(serde::de::Error::duplicate_field("views"));
                            }
                            views__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierTicket {
                    slug: slug__.unwrap_or_default(),
                    title: title__,
                    status: status__,
                    previous_status: previous_status__,
                    category: category__,
                    priority: priority__,
                    tags: tags__.unwrap_or_default(),
                    views: views__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierTicket", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for NotifierViewRef {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.checkout.is_empty() {
            len += 1;
        }
        if !self.view.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.NotifierViewRef", len)?;
        if !self.checkout.is_empty() {
            struct_ser.serialize_field("checkout", &self.checkout)?;
        }
        if !self.view.is_empty() {
            struct_ser.serialize_field("view", &self.view)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for NotifierViewRef {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "checkout",
            "view",
        ];

        enum GeneratedField {
            Checkout,
            View,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "checkout" => Ok(GeneratedField::Checkout),
                            "view" => Ok(GeneratedField::View),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = NotifierViewRef;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.NotifierViewRef")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<NotifierViewRef, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut checkout__ = None;
                let mut view__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Checkout => {
                            if checkout__.is_some() {
                                return Err(serde::de::Error::duplicate_field("checkout"));
                            }
                            checkout__ = Some(map_.next_value()?);
                        }
                        GeneratedField::View => {
                            if view__.is_some() {
                                return Err(serde::de::Error::duplicate_field("view"));
                            }
                            view__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(NotifierViewRef {
                    checkout: checkout__.unwrap_or_default(),
                    view: view__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.NotifierViewRef", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for PluginError {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.code.is_empty() {
            len += 1;
        }
        if !self.message.is_empty() {
            len += 1;
        }
        if self.retry_after_seconds.is_some() {
            len += 1;
        }
        if self.stale {
            len += 1;
        }
        if !self.capability.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.PluginError", len)?;
        if !self.code.is_empty() {
            struct_ser.serialize_field("code", &self.code)?;
        }
        if !self.message.is_empty() {
            struct_ser.serialize_field("message", &self.message)?;
        }
        if let Some(v) = self.retry_after_seconds.as_ref() {
            struct_ser.serialize_field("retryAfterSeconds", ToString::to_string(&v).as_str())?;
        }
        if self.stale {
            struct_ser.serialize_field("stale", &self.stale)?;
        }
        if !self.capability.is_empty() {
            struct_ser.serialize_field("capability", &self.capability)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for PluginError {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "code",
            "message",
            "retry_after_seconds",
            "retryAfterSeconds",
            "stale",
            "capability",
        ];

        enum GeneratedField {
            Code,
            Message,
            RetryAfterSeconds,
            Stale,
            Capability,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "code" => Ok(GeneratedField::Code),
                            "message" => Ok(GeneratedField::Message),
                            "retryAfterSeconds" | "retry_after_seconds" => Ok(GeneratedField::RetryAfterSeconds),
                            "stale" => Ok(GeneratedField::Stale),
                            "capability" => Ok(GeneratedField::Capability),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = PluginError;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.PluginError")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<PluginError, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut code__ = None;
                let mut message__ = None;
                let mut retry_after_seconds__ = None;
                let mut stale__ = None;
                let mut capability__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Code => {
                            if code__.is_some() {
                                return Err(serde::de::Error::duplicate_field("code"));
                            }
                            code__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = Some(map_.next_value()?);
                        }
                        GeneratedField::RetryAfterSeconds => {
                            if retry_after_seconds__.is_some() {
                                return Err(serde::de::Error::duplicate_field("retryAfterSeconds"));
                            }
                            retry_after_seconds__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::Stale => {
                            if stale__.is_some() {
                                return Err(serde::de::Error::duplicate_field("stale"));
                            }
                            stale__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Capability => {
                            if capability__.is_some() {
                                return Err(serde::de::Error::duplicate_field("capability"));
                            }
                            capability__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(PluginError {
                    code: code__.unwrap_or_default(),
                    message: message__.unwrap_or_default(),
                    retry_after_seconds: retry_after_seconds__,
                    stale: stale__.unwrap_or_default(),
                    capability: capability__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.PluginError", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for PluginInfo {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.version.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.PluginInfo", len)?;
        if !self.version.is_empty() {
            struct_ser.serialize_field("version", &self.version)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for PluginInfo {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "version",
        ];

        enum GeneratedField {
            Version,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "version" => Ok(GeneratedField::Version),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = PluginInfo;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.PluginInfo")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<PluginInfo, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut version__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Version => {
                            if version__.is_some() {
                                return Err(serde::de::Error::duplicate_field("version"));
                            }
                            version__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(PluginInfo {
                    version: version__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.PluginInfo", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Request {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.id != 0 {
            len += 1;
        }
        if !self.method.is_empty() {
            len += 1;
        }
        if !self.payload.is_empty() {
            len += 1;
        }
        if self.deadline_ms != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Request", len)?;
        if self.id != 0 {
            struct_ser.serialize_field("id", ToString::to_string(&self.id).as_str())?;
        }
        if !self.method.is_empty() {
            struct_ser.serialize_field("method", &self.method)?;
        }
        if !self.payload.is_empty() {
            struct_ser.serialize_field("payload", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.payload).as_str())?;
        }
        if self.deadline_ms != 0 {
            struct_ser.serialize_field("deadlineMs", ToString::to_string(&self.deadline_ms).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Request {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "method",
            "payload",
            "deadline_ms",
            "deadlineMs",
        ];

        enum GeneratedField {
            Id,
            Method,
            Payload,
            DeadlineMs,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "method" => Ok(GeneratedField::Method),
                            "payload" => Ok(GeneratedField::Payload),
                            "deadlineMs" | "deadline_ms" => Ok(GeneratedField::DeadlineMs),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Request;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Request")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Request, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut method__ = None;
                let mut payload__ = None;
                let mut deadline_ms__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Method => {
                            if method__.is_some() {
                                return Err(serde::de::Error::duplicate_field("method"));
                            }
                            method__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Payload => {
                            if payload__.is_some() {
                                return Err(serde::de::Error::duplicate_field("payload"));
                            }
                            payload__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::DeadlineMs => {
                            if deadline_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("deadlineMs"));
                            }
                            deadline_ms__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Request {
                    id: id__.unwrap_or_default(),
                    method: method__.unwrap_or_default(),
                    payload: payload__.unwrap_or_default(),
                    deadline_ms: deadline_ms__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Request", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for Response {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.id != 0 {
            len += 1;
        }
        if self.outcome.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.Response", len)?;
        if self.id != 0 {
            struct_ser.serialize_field("id", ToString::to_string(&self.id).as_str())?;
        }
        if let Some(v) = self.outcome.as_ref() {
            match v {
                response::Outcome::Payload(v) => {
                    struct_ser.serialize_field("payload", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &v).as_str())?;
                }
                response::Outcome::Error(v) => {
                    struct_ser.serialize_field("error", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for Response {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "payload",
            "error",
        ];

        enum GeneratedField {
            Id,
            Payload,
            Error,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "payload" => Ok(GeneratedField::Payload),
                            "error" => Ok(GeneratedField::Error),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = Response;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.Response")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<Response, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut outcome__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Payload => {
                            if outcome__.is_some() {
                                return Err(serde::de::Error::duplicate_field("payload"));
                            }
                            outcome__ = map_.next_value::<::std::option::Option<::pbjson::private::BytesDeserialize<_>>>()?.map(|x| response::Outcome::Payload(x.0));
                        }
                        GeneratedField::Error => {
                            if outcome__.is_some() {
                                return Err(serde::de::Error::duplicate_field("error"));
                            }
                            outcome__ = map_.next_value::<::std::option::Option<_>>()?.map(response::Outcome::Error)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(Response {
                    id: id__.unwrap_or_default(),
                    outcome: outcome__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.Response", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for SleepRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.millis != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.SleepRequest", len)?;
        if self.millis != 0 {
            struct_ser.serialize_field("millis", ToString::to_string(&self.millis).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for SleepRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "millis",
        ];

        enum GeneratedField {
            Millis,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "millis" => Ok(GeneratedField::Millis),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = SleepRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.SleepRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<SleepRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut millis__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Millis => {
                            if millis__.is_some() {
                                return Err(serde::de::Error::duplicate_field("millis"));
                            }
                            millis__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(SleepRequest {
                    millis: millis__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.SleepRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for StreamItem {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.id != 0 {
            len += 1;
        }
        if !self.payload.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.StreamItem", len)?;
        if self.id != 0 {
            struct_ser.serialize_field("id", ToString::to_string(&self.id).as_str())?;
        }
        if !self.payload.is_empty() {
            struct_ser.serialize_field("payload", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.payload).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for StreamItem {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "payload",
        ];

        enum GeneratedField {
            Id,
            Payload,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "payload" => Ok(GeneratedField::Payload),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = StreamItem;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.StreamItem")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<StreamItem, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut payload__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Payload => {
                            if payload__.is_some() {
                                return Err(serde::de::Error::duplicate_field("payload"));
                            }
                            payload__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(StreamItem {
                    id: id__.unwrap_or_default(),
                    payload: payload__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.StreamItem", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceActor {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.role.is_empty() {
            len += 1;
        }
        if self.id.is_some() {
            len += 1;
        }
        if self.display_name.is_some() {
            len += 1;
        }
        if self.on_behalf_of.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceActor", len)?;
        if !self.role.is_empty() {
            struct_ser.serialize_field("role", &self.role)?;
        }
        if let Some(v) = self.id.as_ref() {
            struct_ser.serialize_field("id", v)?;
        }
        if let Some(v) = self.display_name.as_ref() {
            struct_ser.serialize_field("displayName", v)?;
        }
        if let Some(v) = self.on_behalf_of.as_ref() {
            struct_ser.serialize_field("onBehalfOf", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceActor {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "role",
            "id",
            "display_name",
            "displayName",
            "on_behalf_of",
            "onBehalfOf",
        ];

        enum GeneratedField {
            Role,
            Id,
            DisplayName,
            OnBehalfOf,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "role" => Ok(GeneratedField::Role),
                            "id" => Ok(GeneratedField::Id),
                            "displayName" | "display_name" => Ok(GeneratedField::DisplayName),
                            "onBehalfOf" | "on_behalf_of" => Ok(GeneratedField::OnBehalfOf),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceActor;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceActor")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceActor, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut role__ = None;
                let mut id__ = None;
                let mut display_name__ = None;
                let mut on_behalf_of__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Role => {
                            if role__.is_some() {
                                return Err(serde::de::Error::duplicate_field("role"));
                            }
                            role__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = map_.next_value()?;
                        }
                        GeneratedField::DisplayName => {
                            if display_name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("displayName"));
                            }
                            display_name__ = map_.next_value()?;
                        }
                        GeneratedField::OnBehalfOf => {
                            if on_behalf_of__.is_some() {
                                return Err(serde::de::Error::duplicate_field("onBehalfOf"));
                            }
                            on_behalf_of__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceActor {
                    role: role__.unwrap_or_default(),
                    id: id__,
                    display_name: display_name__,
                    on_behalf_of: on_behalf_of__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceActor", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAddNoteRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if self.mutation.is_some() {
            len += 1;
        }
        if !self.kind.is_empty() {
            len += 1;
        }
        if !self.text.is_empty() {
            len += 1;
        }
        if self.kind_explicit {
            len += 1;
        }
        if self.summary.is_some() {
            len += 1;
        }
        if self.confidence.is_some() {
            len += 1;
        }
        if self.actor.is_some() {
            len += 1;
        }
        if self.ai_feedback.is_some() {
            len += 1;
        }
        if self.human_edited {
            len += 1;
        }
        if self.response_to.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAddNoteRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if let Some(v) = self.mutation.as_ref() {
            struct_ser.serialize_field("mutation", v)?;
        }
        if !self.kind.is_empty() {
            struct_ser.serialize_field("kind", &self.kind)?;
        }
        if !self.text.is_empty() {
            struct_ser.serialize_field("text", &self.text)?;
        }
        if self.kind_explicit {
            struct_ser.serialize_field("kindExplicit", &self.kind_explicit)?;
        }
        if let Some(v) = self.summary.as_ref() {
            struct_ser.serialize_field("summary", v)?;
        }
        if let Some(v) = self.confidence.as_ref() {
            struct_ser.serialize_field("confidence", v)?;
        }
        if let Some(v) = self.actor.as_ref() {
            struct_ser.serialize_field("actor", v)?;
        }
        if let Some(v) = self.ai_feedback.as_ref() {
            struct_ser.serialize_field("aiFeedback", v)?;
        }
        if self.human_edited {
            struct_ser.serialize_field("humanEdited", &self.human_edited)?;
        }
        if let Some(v) = self.response_to.as_ref() {
            struct_ser.serialize_field("responseTo", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAddNoteRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "mutation",
            "kind",
            "text",
            "kind_explicit",
            "kindExplicit",
            "summary",
            "confidence",
            "actor",
            "ai_feedback",
            "aiFeedback",
            "human_edited",
            "humanEdited",
            "response_to",
            "responseTo",
        ];

        enum GeneratedField {
            Ticket,
            Mutation,
            Kind,
            Text,
            KindExplicit,
            Summary,
            Confidence,
            Actor,
            AiFeedback,
            HumanEdited,
            ResponseTo,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "mutation" => Ok(GeneratedField::Mutation),
                            "kind" => Ok(GeneratedField::Kind),
                            "text" => Ok(GeneratedField::Text),
                            "kindExplicit" | "kind_explicit" => Ok(GeneratedField::KindExplicit),
                            "summary" => Ok(GeneratedField::Summary),
                            "confidence" => Ok(GeneratedField::Confidence),
                            "actor" => Ok(GeneratedField::Actor),
                            "aiFeedback" | "ai_feedback" => Ok(GeneratedField::AiFeedback),
                            "humanEdited" | "human_edited" => Ok(GeneratedField::HumanEdited),
                            "responseTo" | "response_to" => Ok(GeneratedField::ResponseTo),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAddNoteRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAddNoteRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAddNoteRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut mutation__ = None;
                let mut kind__ = None;
                let mut text__ = None;
                let mut kind_explicit__ = None;
                let mut summary__ = None;
                let mut confidence__ = None;
                let mut actor__ = None;
                let mut ai_feedback__ = None;
                let mut human_edited__ = None;
                let mut response_to__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Mutation => {
                            if mutation__.is_some() {
                                return Err(serde::de::Error::duplicate_field("mutation"));
                            }
                            mutation__ = map_.next_value()?;
                        }
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Text => {
                            if text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("text"));
                            }
                            text__ = Some(map_.next_value()?);
                        }
                        GeneratedField::KindExplicit => {
                            if kind_explicit__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kindExplicit"));
                            }
                            kind_explicit__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Summary => {
                            if summary__.is_some() {
                                return Err(serde::de::Error::duplicate_field("summary"));
                            }
                            summary__ = map_.next_value()?;
                        }
                        GeneratedField::Confidence => {
                            if confidence__.is_some() {
                                return Err(serde::de::Error::duplicate_field("confidence"));
                            }
                            confidence__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::Actor => {
                            if actor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("actor"));
                            }
                            actor__ = map_.next_value()?;
                        }
                        GeneratedField::AiFeedback => {
                            if ai_feedback__.is_some() {
                                return Err(serde::de::Error::duplicate_field("aiFeedback"));
                            }
                            ai_feedback__ = map_.next_value()?;
                        }
                        GeneratedField::HumanEdited => {
                            if human_edited__.is_some() {
                                return Err(serde::de::Error::duplicate_field("humanEdited"));
                            }
                            human_edited__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ResponseTo => {
                            if response_to__.is_some() {
                                return Err(serde::de::Error::duplicate_field("responseTo"));
                            }
                            response_to__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAddNoteRequest {
                    ticket: ticket__,
                    mutation: mutation__,
                    kind: kind__.unwrap_or_default(),
                    text: text__.unwrap_or_default(),
                    kind_explicit: kind_explicit__.unwrap_or_default(),
                    summary: summary__,
                    confidence: confidence__,
                    actor: actor__,
                    ai_feedback: ai_feedback__,
                    human_edited: human_edited__.unwrap_or_default(),
                    response_to: response_to__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAddNoteRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAdvisoryClaim {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.worker.is_empty() {
            len += 1;
        }
        if !self.operation_id.is_empty() {
            len += 1;
        }
        if self.expires_unix_ms != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAdvisoryClaim", len)?;
        if !self.worker.is_empty() {
            struct_ser.serialize_field("worker", &self.worker)?;
        }
        if !self.operation_id.is_empty() {
            struct_ser.serialize_field("operationId", &self.operation_id)?;
        }
        if self.expires_unix_ms != 0 {
            struct_ser.serialize_field("expiresUnixMs", ToString::to_string(&self.expires_unix_ms).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAdvisoryClaim {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "worker",
            "operation_id",
            "operationId",
            "expires_unix_ms",
            "expiresUnixMs",
        ];

        enum GeneratedField {
            Worker,
            OperationId,
            ExpiresUnixMs,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "worker" => Ok(GeneratedField::Worker),
                            "operationId" | "operation_id" => Ok(GeneratedField::OperationId),
                            "expiresUnixMs" | "expires_unix_ms" => Ok(GeneratedField::ExpiresUnixMs),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAdvisoryClaim;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAdvisoryClaim")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAdvisoryClaim, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut worker__ = None;
                let mut operation_id__ = None;
                let mut expires_unix_ms__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Worker => {
                            if worker__.is_some() {
                                return Err(serde::de::Error::duplicate_field("worker"));
                            }
                            worker__ = Some(map_.next_value()?);
                        }
                        GeneratedField::OperationId => {
                            if operation_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("operationId"));
                            }
                            operation_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ExpiresUnixMs => {
                            if expires_unix_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("expiresUnixMs"));
                            }
                            expires_unix_ms__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAdvisoryClaim {
                    worker: worker__.unwrap_or_default(),
                    operation_id: operation_id__.unwrap_or_default(),
                    expires_unix_ms: expires_unix_ms__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAdvisoryClaim", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAdvisoryClaimsRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if self.now_unix_ms != 0 {
            len += 1;
        }
        if self.skew_allowance_ms != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAdvisoryClaimsRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if self.now_unix_ms != 0 {
            struct_ser.serialize_field("nowUnixMs", ToString::to_string(&self.now_unix_ms).as_str())?;
        }
        if self.skew_allowance_ms != 0 {
            struct_ser.serialize_field("skewAllowanceMs", ToString::to_string(&self.skew_allowance_ms).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAdvisoryClaimsRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now_unix_ms",
            "nowUnixMs",
            "skew_allowance_ms",
            "skewAllowanceMs",
        ];

        enum GeneratedField {
            Ticket,
            NowUnixMs,
            SkewAllowanceMs,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "nowUnixMs" | "now_unix_ms" => Ok(GeneratedField::NowUnixMs),
                            "skewAllowanceMs" | "skew_allowance_ms" => Ok(GeneratedField::SkewAllowanceMs),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAdvisoryClaimsRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAdvisoryClaimsRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAdvisoryClaimsRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now_unix_ms__ = None;
                let mut skew_allowance_ms__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::NowUnixMs => {
                            if now_unix_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nowUnixMs"));
                            }
                            now_unix_ms__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::SkewAllowanceMs => {
                            if skew_allowance_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("skewAllowanceMs"));
                            }
                            skew_allowance_ms__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAdvisoryClaimsRequest {
                    ticket: ticket__,
                    now_unix_ms: now_unix_ms__.unwrap_or_default(),
                    skew_allowance_ms: skew_allowance_ms__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAdvisoryClaimsRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAdvisoryProjection {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.claims.is_empty() {
            len += 1;
        }
        if self.conflicted {
            len += 1;
        }
        if self.invalid_markers != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAdvisoryProjection", len)?;
        if !self.claims.is_empty() {
            struct_ser.serialize_field("claims", &self.claims)?;
        }
        if self.conflicted {
            struct_ser.serialize_field("conflicted", &self.conflicted)?;
        }
        if self.invalid_markers != 0 {
            struct_ser.serialize_field("invalidMarkers", ToString::to_string(&self.invalid_markers).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAdvisoryProjection {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "claims",
            "conflicted",
            "invalid_markers",
            "invalidMarkers",
        ];

        enum GeneratedField {
            Claims,
            Conflicted,
            InvalidMarkers,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "claims" => Ok(GeneratedField::Claims),
                            "conflicted" => Ok(GeneratedField::Conflicted),
                            "invalidMarkers" | "invalid_markers" => Ok(GeneratedField::InvalidMarkers),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAdvisoryProjection;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAdvisoryProjection")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAdvisoryProjection, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut claims__ = None;
                let mut conflicted__ = None;
                let mut invalid_markers__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Claims => {
                            if claims__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claims"));
                            }
                            claims__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Conflicted => {
                            if conflicted__.is_some() {
                                return Err(serde::de::Error::duplicate_field("conflicted"));
                            }
                            conflicted__ = Some(map_.next_value()?);
                        }
                        GeneratedField::InvalidMarkers => {
                            if invalid_markers__.is_some() {
                                return Err(serde::de::Error::duplicate_field("invalidMarkers"));
                            }
                            invalid_markers__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAdvisoryProjection {
                    claims: claims__.unwrap_or_default(),
                    conflicted: conflicted__.unwrap_or_default(),
                    invalid_markers: invalid_markers__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAdvisoryProjection", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAnnotation {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.id.is_empty() {
            len += 1;
        }
        if self.bounds.is_some() {
            len += 1;
        }
        if self.start_ms.is_some() {
            len += 1;
        }
        if self.end_ms.is_some() {
            len += 1;
        }
        if !self.text.is_empty() {
            len += 1;
        }
        if !self.intents.is_empty() {
            len += 1;
        }
        if self.shape.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAnnotation", len)?;
        if !self.id.is_empty() {
            struct_ser.serialize_field("id", &self.id)?;
        }
        if let Some(v) = self.bounds.as_ref() {
            struct_ser.serialize_field("bounds", v)?;
        }
        if let Some(v) = self.start_ms.as_ref() {
            struct_ser.serialize_field("startMs", ToString::to_string(&v).as_str())?;
        }
        if let Some(v) = self.end_ms.as_ref() {
            struct_ser.serialize_field("endMs", ToString::to_string(&v).as_str())?;
        }
        if !self.text.is_empty() {
            struct_ser.serialize_field("text", &self.text)?;
        }
        if !self.intents.is_empty() {
            struct_ser.serialize_field("intents", &self.intents)?;
        }
        if let Some(v) = self.shape.as_ref() {
            match v {
                ticket_source_annotation::Shape::Rect(v) => {
                    struct_ser.serialize_field("rect", v)?;
                }
                ticket_source_annotation::Shape::Strike(v) => {
                    struct_ser.serialize_field("strike", v)?;
                }
                ticket_source_annotation::Shape::Freehand(v) => {
                    struct_ser.serialize_field("freehand", v)?;
                }
                ticket_source_annotation::Shape::Arrow(v) => {
                    struct_ser.serialize_field("arrow", v)?;
                }
                ticket_source_annotation::Shape::Insertion(v) => {
                    struct_ser.serialize_field("insertion", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAnnotation {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "bounds",
            "start_ms",
            "startMs",
            "end_ms",
            "endMs",
            "text",
            "intents",
            "rect",
            "strike",
            "freehand",
            "arrow",
            "insertion",
        ];

        enum GeneratedField {
            Id,
            Bounds,
            StartMs,
            EndMs,
            Text,
            Intents,
            Rect,
            Strike,
            Freehand,
            Arrow,
            Insertion,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "bounds" => Ok(GeneratedField::Bounds),
                            "startMs" | "start_ms" => Ok(GeneratedField::StartMs),
                            "endMs" | "end_ms" => Ok(GeneratedField::EndMs),
                            "text" => Ok(GeneratedField::Text),
                            "intents" => Ok(GeneratedField::Intents),
                            "rect" => Ok(GeneratedField::Rect),
                            "strike" => Ok(GeneratedField::Strike),
                            "freehand" => Ok(GeneratedField::Freehand),
                            "arrow" => Ok(GeneratedField::Arrow),
                            "insertion" => Ok(GeneratedField::Insertion),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAnnotation;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAnnotation")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAnnotation, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut bounds__ = None;
                let mut start_ms__ = None;
                let mut end_ms__ = None;
                let mut text__ = None;
                let mut intents__ = None;
                let mut shape__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Bounds => {
                            if bounds__.is_some() {
                                return Err(serde::de::Error::duplicate_field("bounds"));
                            }
                            bounds__ = map_.next_value()?;
                        }
                        GeneratedField::StartMs => {
                            if start_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("startMs"));
                            }
                            start_ms__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::EndMs => {
                            if end_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("endMs"));
                            }
                            end_ms__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::Text => {
                            if text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("text"));
                            }
                            text__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Intents => {
                            if intents__.is_some() {
                                return Err(serde::de::Error::duplicate_field("intents"));
                            }
                            intents__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Rect => {
                            if shape__.is_some() {
                                return Err(serde::de::Error::duplicate_field("rect"));
                            }
                            shape__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_annotation::Shape::Rect)
;
                        }
                        GeneratedField::Strike => {
                            if shape__.is_some() {
                                return Err(serde::de::Error::duplicate_field("strike"));
                            }
                            shape__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_annotation::Shape::Strike)
;
                        }
                        GeneratedField::Freehand => {
                            if shape__.is_some() {
                                return Err(serde::de::Error::duplicate_field("freehand"));
                            }
                            shape__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_annotation::Shape::Freehand)
;
                        }
                        GeneratedField::Arrow => {
                            if shape__.is_some() {
                                return Err(serde::de::Error::duplicate_field("arrow"));
                            }
                            shape__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_annotation::Shape::Arrow)
;
                        }
                        GeneratedField::Insertion => {
                            if shape__.is_some() {
                                return Err(serde::de::Error::duplicate_field("insertion"));
                            }
                            shape__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_annotation::Shape::Insertion)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAnnotation {
                    id: id__.unwrap_or_default(),
                    bounds: bounds__,
                    start_ms: start_ms__,
                    end_ms: end_ms__,
                    text: text__.unwrap_or_default(),
                    intents: intents__.unwrap_or_default(),
                    shape: shape__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAnnotation", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAppendAdvisoryClaimEventRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.scope.is_some() {
            len += 1;
        }
        if !self.worker.is_empty() {
            len += 1;
        }
        if !self.operation_id.is_empty() {
            len += 1;
        }
        if self.event.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAppendAdvisoryClaimEventRequest", len)?;
        if let Some(v) = self.scope.as_ref() {
            struct_ser.serialize_field("scope", v)?;
        }
        if !self.worker.is_empty() {
            struct_ser.serialize_field("worker", &self.worker)?;
        }
        if !self.operation_id.is_empty() {
            struct_ser.serialize_field("operationId", &self.operation_id)?;
        }
        if let Some(v) = self.event.as_ref() {
            match v {
                ticket_source_append_advisory_claim_event_request::Event::ClaimExpiresUnixMs(v) => {
                    struct_ser.serialize_field("claimExpiresUnixMs", ToString::to_string(&v).as_str())?;
                }
                ticket_source_append_advisory_claim_event_request::Event::RenewExpiresUnixMs(v) => {
                    struct_ser.serialize_field("renewExpiresUnixMs", ToString::to_string(&v).as_str())?;
                }
                ticket_source_append_advisory_claim_event_request::Event::Release(v) => {
                    struct_ser.serialize_field("release", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAppendAdvisoryClaimEventRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "scope",
            "worker",
            "operation_id",
            "operationId",
            "claim_expires_unix_ms",
            "claimExpiresUnixMs",
            "renew_expires_unix_ms",
            "renewExpiresUnixMs",
            "release",
        ];

        enum GeneratedField {
            Scope,
            Worker,
            OperationId,
            ClaimExpiresUnixMs,
            RenewExpiresUnixMs,
            Release,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "scope" => Ok(GeneratedField::Scope),
                            "worker" => Ok(GeneratedField::Worker),
                            "operationId" | "operation_id" => Ok(GeneratedField::OperationId),
                            "claimExpiresUnixMs" | "claim_expires_unix_ms" => Ok(GeneratedField::ClaimExpiresUnixMs),
                            "renewExpiresUnixMs" | "renew_expires_unix_ms" => Ok(GeneratedField::RenewExpiresUnixMs),
                            "release" => Ok(GeneratedField::Release),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAppendAdvisoryClaimEventRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAppendAdvisoryClaimEventRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAppendAdvisoryClaimEventRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut scope__ = None;
                let mut worker__ = None;
                let mut operation_id__ = None;
                let mut event__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Scope => {
                            if scope__.is_some() {
                                return Err(serde::de::Error::duplicate_field("scope"));
                            }
                            scope__ = map_.next_value()?;
                        }
                        GeneratedField::Worker => {
                            if worker__.is_some() {
                                return Err(serde::de::Error::duplicate_field("worker"));
                            }
                            worker__ = Some(map_.next_value()?);
                        }
                        GeneratedField::OperationId => {
                            if operation_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("operationId"));
                            }
                            operation_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ClaimExpiresUnixMs => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimExpiresUnixMs"));
                            }
                            event__ = map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| ticket_source_append_advisory_claim_event_request::Event::ClaimExpiresUnixMs(x.0));
                        }
                        GeneratedField::RenewExpiresUnixMs => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("renewExpiresUnixMs"));
                            }
                            event__ = map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| ticket_source_append_advisory_claim_event_request::Event::RenewExpiresUnixMs(x.0));
                        }
                        GeneratedField::Release => {
                            if event__.is_some() {
                                return Err(serde::de::Error::duplicate_field("release"));
                            }
                            event__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_append_advisory_claim_event_request::Event::Release)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAppendAdvisoryClaimEventRequest {
                    scope: scope__,
                    worker: worker__.unwrap_or_default(),
                    operation_id: operation_id__.unwrap_or_default(),
                    event: event__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAppendAdvisoryClaimEventRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceArrow {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.start_head.is_some() {
            len += 1;
        }
        if self.end_head.is_some() {
            len += 1;
        }
        if !self.points.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceArrow", len)?;
        if let Some(v) = self.start_head.as_ref() {
            struct_ser.serialize_field("startHead", v)?;
        }
        if let Some(v) = self.end_head.as_ref() {
            struct_ser.serialize_field("endHead", v)?;
        }
        if !self.points.is_empty() {
            struct_ser.serialize_field("points", &self.points)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceArrow {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "start_head",
            "startHead",
            "end_head",
            "endHead",
            "points",
        ];

        enum GeneratedField {
            StartHead,
            EndHead,
            Points,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "startHead" | "start_head" => Ok(GeneratedField::StartHead),
                            "endHead" | "end_head" => Ok(GeneratedField::EndHead),
                            "points" => Ok(GeneratedField::Points),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceArrow;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceArrow")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceArrow, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut start_head__ = None;
                let mut end_head__ = None;
                let mut points__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::StartHead => {
                            if start_head__.is_some() {
                                return Err(serde::de::Error::duplicate_field("startHead"));
                            }
                            start_head__ = map_.next_value()?;
                        }
                        GeneratedField::EndHead => {
                            if end_head__.is_some() {
                                return Err(serde::de::Error::duplicate_field("endHead"));
                            }
                            end_head__ = map_.next_value()?;
                        }
                        GeneratedField::Points => {
                            if points__.is_some() {
                                return Err(serde::de::Error::duplicate_field("points"));
                            }
                            points__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceArrow {
                    start_head: start_head__,
                    end_head: end_head__,
                    points: points__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceArrow", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAssignRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if self.assignees.is_some() {
            len += 1;
        }
        if !self.reviews.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAssignRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if let Some(v) = self.assignees.as_ref() {
            struct_ser.serialize_field("assignees", v)?;
        }
        if !self.reviews.is_empty() {
            struct_ser.serialize_field("reviews", &self.reviews)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAssignRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
            "assignees",
            "reviews",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            Assignees,
            Reviews,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            "assignees" => Ok(GeneratedField::Assignees),
                            "reviews" => Ok(GeneratedField::Reviews),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAssignRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAssignRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAssignRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                let mut assignees__ = None;
                let mut reviews__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Assignees => {
                            if assignees__.is_some() {
                                return Err(serde::de::Error::duplicate_field("assignees"));
                            }
                            assignees__ = map_.next_value()?;
                        }
                        GeneratedField::Reviews => {
                            if reviews__.is_some() {
                                return Err(serde::de::Error::duplicate_field("reviews"));
                            }
                            reviews__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAssignRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                    assignees: assignees__,
                    reviews: reviews__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAssignRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAttachment {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.id.is_empty() {
            len += 1;
        }
        if !self.filename.is_empty() {
            len += 1;
        }
        if !self.created_at.is_empty() {
            len += 1;
        }
        if self.batch_id.is_some() {
            len += 1;
        }
        if self.batch_label.is_some() {
            len += 1;
        }
        if self.actor.is_some() {
            len += 1;
        }
        if self.purpose.is_some() {
            len += 1;
        }
        if !self.annotations.is_empty() {
            len += 1;
        }
        if self.crop.is_some() {
            len += 1;
        }
        if self.revision.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAttachment", len)?;
        if !self.id.is_empty() {
            struct_ser.serialize_field("id", &self.id)?;
        }
        if !self.filename.is_empty() {
            struct_ser.serialize_field("filename", &self.filename)?;
        }
        if !self.created_at.is_empty() {
            struct_ser.serialize_field("createdAt", &self.created_at)?;
        }
        if let Some(v) = self.batch_id.as_ref() {
            struct_ser.serialize_field("batchId", v)?;
        }
        if let Some(v) = self.batch_label.as_ref() {
            struct_ser.serialize_field("batchLabel", v)?;
        }
        if let Some(v) = self.actor.as_ref() {
            struct_ser.serialize_field("actor", v)?;
        }
        if let Some(v) = self.purpose.as_ref() {
            struct_ser.serialize_field("purpose", v)?;
        }
        if !self.annotations.is_empty() {
            struct_ser.serialize_field("annotations", &self.annotations)?;
        }
        if let Some(v) = self.crop.as_ref() {
            struct_ser.serialize_field("crop", v)?;
        }
        if let Some(v) = self.revision.as_ref() {
            struct_ser.serialize_field("revision", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAttachment {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "filename",
            "created_at",
            "createdAt",
            "batch_id",
            "batchId",
            "batch_label",
            "batchLabel",
            "actor",
            "purpose",
            "annotations",
            "crop",
            "revision",
        ];

        enum GeneratedField {
            Id,
            Filename,
            CreatedAt,
            BatchId,
            BatchLabel,
            Actor,
            Purpose,
            Annotations,
            Crop,
            Revision,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "filename" => Ok(GeneratedField::Filename),
                            "createdAt" | "created_at" => Ok(GeneratedField::CreatedAt),
                            "batchId" | "batch_id" => Ok(GeneratedField::BatchId),
                            "batchLabel" | "batch_label" => Ok(GeneratedField::BatchLabel),
                            "actor" => Ok(GeneratedField::Actor),
                            "purpose" => Ok(GeneratedField::Purpose),
                            "annotations" => Ok(GeneratedField::Annotations),
                            "crop" => Ok(GeneratedField::Crop),
                            "revision" => Ok(GeneratedField::Revision),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAttachment;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAttachment")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAttachment, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut filename__ = None;
                let mut created_at__ = None;
                let mut batch_id__ = None;
                let mut batch_label__ = None;
                let mut actor__ = None;
                let mut purpose__ = None;
                let mut annotations__ = None;
                let mut crop__ = None;
                let mut revision__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Filename => {
                            if filename__.is_some() {
                                return Err(serde::de::Error::duplicate_field("filename"));
                            }
                            filename__ = Some(map_.next_value()?);
                        }
                        GeneratedField::CreatedAt => {
                            if created_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdAt"));
                            }
                            created_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::BatchId => {
                            if batch_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("batchId"));
                            }
                            batch_id__ = map_.next_value()?;
                        }
                        GeneratedField::BatchLabel => {
                            if batch_label__.is_some() {
                                return Err(serde::de::Error::duplicate_field("batchLabel"));
                            }
                            batch_label__ = map_.next_value()?;
                        }
                        GeneratedField::Actor => {
                            if actor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("actor"));
                            }
                            actor__ = map_.next_value()?;
                        }
                        GeneratedField::Purpose => {
                            if purpose__.is_some() {
                                return Err(serde::de::Error::duplicate_field("purpose"));
                            }
                            purpose__ = map_.next_value()?;
                        }
                        GeneratedField::Annotations => {
                            if annotations__.is_some() {
                                return Err(serde::de::Error::duplicate_field("annotations"));
                            }
                            annotations__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Crop => {
                            if crop__.is_some() {
                                return Err(serde::de::Error::duplicate_field("crop"));
                            }
                            crop__ = map_.next_value()?;
                        }
                        GeneratedField::Revision => {
                            if revision__.is_some() {
                                return Err(serde::de::Error::duplicate_field("revision"));
                            }
                            revision__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAttachment {
                    id: id__.unwrap_or_default(),
                    filename: filename__.unwrap_or_default(),
                    created_at: created_at__.unwrap_or_default(),
                    batch_id: batch_id__,
                    batch_label: batch_label__,
                    actor: actor__,
                    purpose: purpose__,
                    annotations: annotations__.unwrap_or_default(),
                    crop: crop__,
                    revision: revision__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAttachment", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAuthCredentials {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.values.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAuthCredentials", len)?;
        if !self.values.is_empty() {
            struct_ser.serialize_field("values", &self.values)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAuthCredentials {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "values",
        ];

        enum GeneratedField {
            Values,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "values" => Ok(GeneratedField::Values),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAuthCredentials;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAuthCredentials")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAuthCredentials, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut values__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Values => {
                            if values__.is_some() {
                                return Err(serde::de::Error::duplicate_field("values"));
                            }
                            values__ = Some(
                                map_.next_value::<std::collections::HashMap<_, _>>()?
                            );
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAuthCredentials {
                    values: values__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAuthCredentials", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAuthPending {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.retry_after_seconds != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAuthPending", len)?;
        if self.retry_after_seconds != 0 {
            struct_ser.serialize_field("retryAfterSeconds", &self.retry_after_seconds)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAuthPending {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "retry_after_seconds",
            "retryAfterSeconds",
        ];

        enum GeneratedField {
            RetryAfterSeconds,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "retryAfterSeconds" | "retry_after_seconds" => Ok(GeneratedField::RetryAfterSeconds),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAuthPending;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAuthPending")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAuthPending, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut retry_after_seconds__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::RetryAfterSeconds => {
                            if retry_after_seconds__.is_some() {
                                return Err(serde::de::Error::duplicate_field("retryAfterSeconds"));
                            }
                            retry_after_seconds__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAuthPending {
                    retry_after_seconds: retry_after_seconds__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAuthPending", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceAuthPrompt {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.flow_id.is_empty() {
            len += 1;
        }
        if self.verification_uri.is_some() {
            len += 1;
        }
        if self.user_code.is_some() {
            len += 1;
        }
        if self.instruction.is_some() {
            len += 1;
        }
        if self.expires_in_seconds.is_some() {
            len += 1;
        }
        if self.poll_after_seconds.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceAuthPrompt", len)?;
        if !self.flow_id.is_empty() {
            struct_ser.serialize_field("flowId", &self.flow_id)?;
        }
        if let Some(v) = self.verification_uri.as_ref() {
            struct_ser.serialize_field("verificationUri", v)?;
        }
        if let Some(v) = self.user_code.as_ref() {
            struct_ser.serialize_field("userCode", v)?;
        }
        if let Some(v) = self.instruction.as_ref() {
            struct_ser.serialize_field("instruction", v)?;
        }
        if let Some(v) = self.expires_in_seconds.as_ref() {
            struct_ser.serialize_field("expiresInSeconds", v)?;
        }
        if let Some(v) = self.poll_after_seconds.as_ref() {
            struct_ser.serialize_field("pollAfterSeconds", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceAuthPrompt {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "flow_id",
            "flowId",
            "verification_uri",
            "verificationUri",
            "user_code",
            "userCode",
            "instruction",
            "expires_in_seconds",
            "expiresInSeconds",
            "poll_after_seconds",
            "pollAfterSeconds",
        ];

        enum GeneratedField {
            FlowId,
            VerificationUri,
            UserCode,
            Instruction,
            ExpiresInSeconds,
            PollAfterSeconds,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "flowId" | "flow_id" => Ok(GeneratedField::FlowId),
                            "verificationUri" | "verification_uri" => Ok(GeneratedField::VerificationUri),
                            "userCode" | "user_code" => Ok(GeneratedField::UserCode),
                            "instruction" => Ok(GeneratedField::Instruction),
                            "expiresInSeconds" | "expires_in_seconds" => Ok(GeneratedField::ExpiresInSeconds),
                            "pollAfterSeconds" | "poll_after_seconds" => Ok(GeneratedField::PollAfterSeconds),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceAuthPrompt;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceAuthPrompt")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceAuthPrompt, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut flow_id__ = None;
                let mut verification_uri__ = None;
                let mut user_code__ = None;
                let mut instruction__ = None;
                let mut expires_in_seconds__ = None;
                let mut poll_after_seconds__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::FlowId => {
                            if flow_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("flowId"));
                            }
                            flow_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::VerificationUri => {
                            if verification_uri__.is_some() {
                                return Err(serde::de::Error::duplicate_field("verificationUri"));
                            }
                            verification_uri__ = map_.next_value()?;
                        }
                        GeneratedField::UserCode => {
                            if user_code__.is_some() {
                                return Err(serde::de::Error::duplicate_field("userCode"));
                            }
                            user_code__ = map_.next_value()?;
                        }
                        GeneratedField::Instruction => {
                            if instruction__.is_some() {
                                return Err(serde::de::Error::duplicate_field("instruction"));
                            }
                            instruction__ = map_.next_value()?;
                        }
                        GeneratedField::ExpiresInSeconds => {
                            if expires_in_seconds__.is_some() {
                                return Err(serde::de::Error::duplicate_field("expiresInSeconds"));
                            }
                            expires_in_seconds__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::PollAfterSeconds => {
                            if poll_after_seconds__.is_some() {
                                return Err(serde::de::Error::duplicate_field("pollAfterSeconds"));
                            }
                            poll_after_seconds__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceAuthPrompt {
                    flow_id: flow_id__.unwrap_or_default(),
                    verification_uri: verification_uri__,
                    user_code: user_code__,
                    instruction: instruction__,
                    expires_in_seconds: expires_in_seconds__,
                    poll_after_seconds: poll_after_seconds__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceAuthPrompt", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceBeginAttachmentUploadRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if self.attachment.is_some() {
            len += 1;
        }
        if self.size_bytes != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceBeginAttachmentUploadRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if let Some(v) = self.attachment.as_ref() {
            struct_ser.serialize_field("attachment", v)?;
        }
        if self.size_bytes != 0 {
            struct_ser.serialize_field("sizeBytes", ToString::to_string(&self.size_bytes).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceBeginAttachmentUploadRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "attachment",
            "size_bytes",
            "sizeBytes",
        ];

        enum GeneratedField {
            Ticket,
            Attachment,
            SizeBytes,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "attachment" => Ok(GeneratedField::Attachment),
                            "sizeBytes" | "size_bytes" => Ok(GeneratedField::SizeBytes),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceBeginAttachmentUploadRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceBeginAttachmentUploadRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceBeginAttachmentUploadRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut attachment__ = None;
                let mut size_bytes__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Attachment => {
                            if attachment__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachment"));
                            }
                            attachment__ = map_.next_value()?;
                        }
                        GeneratedField::SizeBytes => {
                            if size_bytes__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sizeBytes"));
                            }
                            size_bytes__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceBeginAttachmentUploadRequest {
                    ticket: ticket__,
                    attachment: attachment__,
                    size_bytes: size_bytes__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceBeginAttachmentUploadRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceBeginAuthRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.locator.is_empty() {
            len += 1;
        }
        if !self.settings.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceBeginAuthRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.locator.is_empty() {
            struct_ser.serialize_field("locator", &self.locator)?;
        }
        if !self.settings.is_empty() {
            struct_ser.serialize_field("settings", &self.settings)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceBeginAuthRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "locator",
            "settings",
        ];

        enum GeneratedField {
            ConnectionId,
            Locator,
            Settings,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "locator" => Ok(GeneratedField::Locator),
                            "settings" => Ok(GeneratedField::Settings),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceBeginAuthRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceBeginAuthRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceBeginAuthRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut locator__ = None;
                let mut settings__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Locator => {
                            if locator__.is_some() {
                                return Err(serde::de::Error::duplicate_field("locator"));
                            }
                            locator__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Settings => {
                            if settings__.is_some() {
                                return Err(serde::de::Error::duplicate_field("settings"));
                            }
                            settings__ = Some(
                                map_.next_value::<std::collections::HashMap<_, _>>()?
                            );
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceBeginAuthRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    locator: locator__.unwrap_or_default(),
                    settings: settings__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceBeginAuthRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceChange {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if self.kind != 0 {
            len += 1;
        }
        if !self.cursor.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceChange", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if self.kind != 0 {
            let v = TicketSourceChangeKind::try_from(self.kind)
                .map_err(|_| serde::ser::Error::custom(format!("Invalid variant {}", self.kind)))?;
            struct_ser.serialize_field("kind", &v)?;
        }
        if !self.cursor.is_empty() {
            struct_ser.serialize_field("cursor", &self.cursor)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceChange {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "kind",
            "cursor",
        ];

        enum GeneratedField {
            Ticket,
            Kind,
            Cursor,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "kind" => Ok(GeneratedField::Kind),
                            "cursor" => Ok(GeneratedField::Cursor),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceChange;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceChange")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceChange, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut kind__ = None;
                let mut cursor__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = Some(map_.next_value::<TicketSourceChangeKind>()? as i32);
                        }
                        GeneratedField::Cursor => {
                            if cursor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cursor"));
                            }
                            cursor__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceChange {
                    ticket: ticket__,
                    kind: kind__.unwrap_or_default(),
                    cursor: cursor__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceChange", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceChangeKind {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let variant = match self {
            Self::Unspecified => "TICKET_SOURCE_CHANGE_KIND_UNSPECIFIED",
            Self::Upsert => "TICKET_SOURCE_CHANGE_KIND_UPSERT",
            Self::Delete => "TICKET_SOURCE_CHANGE_KIND_DELETE",
        };
        serializer.serialize_str(variant)
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceChangeKind {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "TICKET_SOURCE_CHANGE_KIND_UNSPECIFIED",
            "TICKET_SOURCE_CHANGE_KIND_UPSERT",
            "TICKET_SOURCE_CHANGE_KIND_DELETE",
        ];

        struct GeneratedVisitor;

        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceChangeKind;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "expected one of: {:?}", &FIELDS)
            }

            fn visit_i64<E>(self, v: i64) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                i32::try_from(v)
                    .ok()
                    .and_then(|x| x.try_into().ok())
                    .ok_or_else(|| {
                        serde::de::Error::invalid_value(serde::de::Unexpected::Signed(v), &self)
                    })
            }

            fn visit_u64<E>(self, v: u64) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                i32::try_from(v)
                    .ok()
                    .and_then(|x| x.try_into().ok())
                    .ok_or_else(|| {
                        serde::de::Error::invalid_value(serde::de::Unexpected::Unsigned(v), &self)
                    })
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                match value {
                    "TICKET_SOURCE_CHANGE_KIND_UNSPECIFIED" => Ok(TicketSourceChangeKind::Unspecified),
                    "TICKET_SOURCE_CHANGE_KIND_UPSERT" => Ok(TicketSourceChangeKind::Upsert),
                    "TICKET_SOURCE_CHANGE_KIND_DELETE" => Ok(TicketSourceChangeKind::Delete),
                    _ => Err(serde::de::Error::unknown_variant(value, FIELDS)),
                }
            }
        }
        deserializer.deserialize_any(GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceChunk {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.offset != 0 {
            len += 1;
        }
        if !self.data.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceChunk", len)?;
        if self.offset != 0 {
            struct_ser.serialize_field("offset", ToString::to_string(&self.offset).as_str())?;
        }
        if !self.data.is_empty() {
            struct_ser.serialize_field("data", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.data).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceChunk {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "offset",
            "data",
        ];

        enum GeneratedField {
            Offset,
            Data,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "offset" => Ok(GeneratedField::Offset),
                            "data" => Ok(GeneratedField::Data),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceChunk;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceChunk")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceChunk, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut offset__ = None;
                let mut data__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Offset => {
                            if offset__.is_some() {
                                return Err(serde::de::Error::duplicate_field("offset"));
                            }
                            offset__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Data => {
                            if data__.is_some() {
                                return Err(serde::de::Error::duplicate_field("data"));
                            }
                            data__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceChunk {
                    offset: offset__.unwrap_or_default(),
                    data: data__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceChunk", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceClaimEvent {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.id.is_empty() {
            len += 1;
        }
        if !self.kind.is_empty() {
            len += 1;
        }
        if !self.worker.is_empty() {
            len += 1;
        }
        if !self.at.is_empty() {
            len += 1;
        }
        if self.lease_expires_at.is_some() {
            len += 1;
        }
        if self.eta_at.is_some() {
            len += 1;
        }
        if self.worker_label.is_some() {
            len += 1;
        }
        if self.host.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceClaimEvent", len)?;
        if !self.id.is_empty() {
            struct_ser.serialize_field("id", &self.id)?;
        }
        if !self.kind.is_empty() {
            struct_ser.serialize_field("kind", &self.kind)?;
        }
        if !self.worker.is_empty() {
            struct_ser.serialize_field("worker", &self.worker)?;
        }
        if !self.at.is_empty() {
            struct_ser.serialize_field("at", &self.at)?;
        }
        if let Some(v) = self.lease_expires_at.as_ref() {
            struct_ser.serialize_field("leaseExpiresAt", v)?;
        }
        if let Some(v) = self.eta_at.as_ref() {
            struct_ser.serialize_field("etaAt", v)?;
        }
        if let Some(v) = self.worker_label.as_ref() {
            struct_ser.serialize_field("workerLabel", v)?;
        }
        if let Some(v) = self.host.as_ref() {
            struct_ser.serialize_field("host", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceClaimEvent {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "kind",
            "worker",
            "at",
            "lease_expires_at",
            "leaseExpiresAt",
            "eta_at",
            "etaAt",
            "worker_label",
            "workerLabel",
            "host",
        ];

        enum GeneratedField {
            Id,
            Kind,
            Worker,
            At,
            LeaseExpiresAt,
            EtaAt,
            WorkerLabel,
            Host,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "kind" => Ok(GeneratedField::Kind),
                            "worker" => Ok(GeneratedField::Worker),
                            "at" => Ok(GeneratedField::At),
                            "leaseExpiresAt" | "lease_expires_at" => Ok(GeneratedField::LeaseExpiresAt),
                            "etaAt" | "eta_at" => Ok(GeneratedField::EtaAt),
                            "workerLabel" | "worker_label" => Ok(GeneratedField::WorkerLabel),
                            "host" => Ok(GeneratedField::Host),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceClaimEvent;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceClaimEvent")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceClaimEvent, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut kind__ = None;
                let mut worker__ = None;
                let mut at__ = None;
                let mut lease_expires_at__ = None;
                let mut eta_at__ = None;
                let mut worker_label__ = None;
                let mut host__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Worker => {
                            if worker__.is_some() {
                                return Err(serde::de::Error::duplicate_field("worker"));
                            }
                            worker__ = Some(map_.next_value()?);
                        }
                        GeneratedField::At => {
                            if at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("at"));
                            }
                            at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::LeaseExpiresAt => {
                            if lease_expires_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("leaseExpiresAt"));
                            }
                            lease_expires_at__ = map_.next_value()?;
                        }
                        GeneratedField::EtaAt => {
                            if eta_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("etaAt"));
                            }
                            eta_at__ = map_.next_value()?;
                        }
                        GeneratedField::WorkerLabel => {
                            if worker_label__.is_some() {
                                return Err(serde::de::Error::duplicate_field("workerLabel"));
                            }
                            worker_label__ = map_.next_value()?;
                        }
                        GeneratedField::Host => {
                            if host__.is_some() {
                                return Err(serde::de::Error::duplicate_field("host"));
                            }
                            host__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceClaimEvent {
                    id: id__.unwrap_or_default(),
                    kind: kind__.unwrap_or_default(),
                    worker: worker__.unwrap_or_default(),
                    at: at__.unwrap_or_default(),
                    lease_expires_at: lease_expires_at__,
                    eta_at: eta_at__,
                    worker_label: worker_label__,
                    host: host__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceClaimEvent", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceClaimNextRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if !self.lease_expires.is_empty() {
            len += 1;
        }
        if !self.worker.is_empty() {
            len += 1;
        }
        if self.label.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceClaimNextRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if !self.lease_expires.is_empty() {
            struct_ser.serialize_field("leaseExpires", &self.lease_expires)?;
        }
        if !self.worker.is_empty() {
            struct_ser.serialize_field("worker", &self.worker)?;
        }
        if let Some(v) = self.label.as_ref() {
            struct_ser.serialize_field("label", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceClaimNextRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "now",
            "lease_expires",
            "leaseExpires",
            "worker",
            "label",
        ];

        enum GeneratedField {
            ConnectionId,
            Now,
            LeaseExpires,
            Worker,
            Label,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "now" => Ok(GeneratedField::Now),
                            "leaseExpires" | "lease_expires" => Ok(GeneratedField::LeaseExpires),
                            "worker" => Ok(GeneratedField::Worker),
                            "label" => Ok(GeneratedField::Label),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceClaimNextRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceClaimNextRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceClaimNextRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut now__ = None;
                let mut lease_expires__ = None;
                let mut worker__ = None;
                let mut label__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::LeaseExpires => {
                            if lease_expires__.is_some() {
                                return Err(serde::de::Error::duplicate_field("leaseExpires"));
                            }
                            lease_expires__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Worker => {
                            if worker__.is_some() {
                                return Err(serde::de::Error::duplicate_field("worker"));
                            }
                            worker__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Label => {
                            if label__.is_some() {
                                return Err(serde::de::Error::duplicate_field("label"));
                            }
                            label__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceClaimNextRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    now: now__.unwrap_or_default(),
                    lease_expires: lease_expires__.unwrap_or_default(),
                    worker: worker__.unwrap_or_default(),
                    label: label__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceClaimNextRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceCloseRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if !self.reason.is_empty() {
            len += 1;
        }
        if self.duplicate_of.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceCloseRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if !self.reason.is_empty() {
            struct_ser.serialize_field("reason", &self.reason)?;
        }
        if let Some(v) = self.duplicate_of.as_ref() {
            struct_ser.serialize_field("duplicateOf", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceCloseRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
            "reason",
            "duplicate_of",
            "duplicateOf",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            Reason,
            DuplicateOf,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            "reason" => Ok(GeneratedField::Reason),
                            "duplicateOf" | "duplicate_of" => Ok(GeneratedField::DuplicateOf),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceCloseRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceCloseRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceCloseRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                let mut reason__ = None;
                let mut duplicate_of__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Reason => {
                            if reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("reason"));
                            }
                            reason__ = Some(map_.next_value()?);
                        }
                        GeneratedField::DuplicateOf => {
                            if duplicate_of__.is_some() {
                                return Err(serde::de::Error::duplicate_field("duplicateOf"));
                            }
                            duplicate_of__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceCloseRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                    reason: reason__.unwrap_or_default(),
                    duplicate_of: duplicate_of__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceCloseRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceCompleteAuthRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.flow_id.is_empty() {
            len += 1;
        }
        if !self.input.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceCompleteAuthRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.flow_id.is_empty() {
            struct_ser.serialize_field("flowId", &self.flow_id)?;
        }
        if !self.input.is_empty() {
            struct_ser.serialize_field("input", &self.input)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceCompleteAuthRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "flow_id",
            "flowId",
            "input",
        ];

        enum GeneratedField {
            ConnectionId,
            FlowId,
            Input,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "flowId" | "flow_id" => Ok(GeneratedField::FlowId),
                            "input" => Ok(GeneratedField::Input),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceCompleteAuthRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceCompleteAuthRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceCompleteAuthRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut flow_id__ = None;
                let mut input__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::FlowId => {
                            if flow_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("flowId"));
                            }
                            flow_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Input => {
                            if input__.is_some() {
                                return Err(serde::de::Error::duplicate_field("input"));
                            }
                            input__ = Some(
                                map_.next_value::<std::collections::HashMap<_, _>>()?
                            );
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceCompleteAuthRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    flow_id: flow_id__.unwrap_or_default(),
                    input: input__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceCompleteAuthRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceCompleteAuthResponse {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.state.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceCompleteAuthResponse", len)?;
        if let Some(v) = self.state.as_ref() {
            match v {
                ticket_source_complete_auth_response::State::Pending(v) => {
                    struct_ser.serialize_field("pending", v)?;
                }
                ticket_source_complete_auth_response::State::Authorized(v) => {
                    struct_ser.serialize_field("authorized", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceCompleteAuthResponse {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "pending",
            "authorized",
        ];

        enum GeneratedField {
            Pending,
            Authorized,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "pending" => Ok(GeneratedField::Pending),
                            "authorized" => Ok(GeneratedField::Authorized),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceCompleteAuthResponse;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceCompleteAuthResponse")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceCompleteAuthResponse, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut state__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Pending => {
                            if state__.is_some() {
                                return Err(serde::de::Error::duplicate_field("pending"));
                            }
                            state__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_complete_auth_response::State::Pending)
;
                        }
                        GeneratedField::Authorized => {
                            if state__.is_some() {
                                return Err(serde::de::Error::duplicate_field("authorized"));
                            }
                            state__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_complete_auth_response::State::Authorized)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceCompleteAuthResponse {
                    state: state__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceCompleteAuthResponse", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceConfidenceChange {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.change.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceConfidenceChange", len)?;
        if let Some(v) = self.change.as_ref() {
            match v {
                ticket_source_confidence_change::Change::Set(v) => {
                    struct_ser.serialize_field("set", v)?;
                }
                ticket_source_confidence_change::Change::Clear(v) => {
                    struct_ser.serialize_field("clear", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceConfidenceChange {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "set",
            "clear",
        ];

        enum GeneratedField {
            Set,
            Clear,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "set" => Ok(GeneratedField::Set),
                            "clear" => Ok(GeneratedField::Clear),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceConfidenceChange;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceConfidenceChange")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceConfidenceChange, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut change__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Set => {
                            if change__.is_some() {
                                return Err(serde::de::Error::duplicate_field("set"));
                            }
                            change__ = map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| ticket_source_confidence_change::Change::Set(x.0));
                        }
                        GeneratedField::Clear => {
                            if change__.is_some() {
                                return Err(serde::de::Error::duplicate_field("clear"));
                            }
                            change__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_confidence_change::Change::Clear)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceConfidenceChange {
                    change: change__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceConfidenceChange", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceConfigureRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.locator.is_empty() {
            len += 1;
        }
        if !self.settings.is_empty() {
            len += 1;
        }
        if !self.credentials.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceConfigureRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.locator.is_empty() {
            struct_ser.serialize_field("locator", &self.locator)?;
        }
        if !self.settings.is_empty() {
            struct_ser.serialize_field("settings", &self.settings)?;
        }
        if !self.credentials.is_empty() {
            struct_ser.serialize_field("credentials", &self.credentials)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceConfigureRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "locator",
            "settings",
            "credentials",
        ];

        enum GeneratedField {
            ConnectionId,
            Locator,
            Settings,
            Credentials,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "locator" => Ok(GeneratedField::Locator),
                            "settings" => Ok(GeneratedField::Settings),
                            "credentials" => Ok(GeneratedField::Credentials),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceConfigureRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceConfigureRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceConfigureRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut locator__ = None;
                let mut settings__ = None;
                let mut credentials__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Locator => {
                            if locator__.is_some() {
                                return Err(serde::de::Error::duplicate_field("locator"));
                            }
                            locator__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Settings => {
                            if settings__.is_some() {
                                return Err(serde::de::Error::duplicate_field("settings"));
                            }
                            settings__ = Some(
                                map_.next_value::<std::collections::HashMap<_, _>>()?
                            );
                        }
                        GeneratedField::Credentials => {
                            if credentials__.is_some() {
                                return Err(serde::de::Error::duplicate_field("credentials"));
                            }
                            credentials__ = Some(
                                map_.next_value::<std::collections::HashMap<_, _>>()?
                            );
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceConfigureRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    locator: locator__.unwrap_or_default(),
                    settings: settings__.unwrap_or_default(),
                    credentials: credentials__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceConfigureRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceCreateRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.mutation.is_some() {
            len += 1;
        }
        if !self.title.is_empty() {
            len += 1;
        }
        if !self.category.is_empty() {
            len += 1;
        }
        if !self.priority.is_empty() {
            len += 1;
        }
        if !self.status.is_empty() {
            len += 1;
        }
        if !self.details.is_empty() {
            len += 1;
        }
        if !self.tags.is_empty() {
            len += 1;
        }
        if self.up_next {
            len += 1;
        }
        if !self.blocked_by.is_empty() {
            len += 1;
        }
        if self.transfer.is_some() {
            len += 1;
        }
        if self.created_by.is_some() {
            len += 1;
        }
        if self.group.is_some() {
            len += 1;
        }
        if self.milestone.is_some() {
            len += 1;
        }
        if self.due_on.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceCreateRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.mutation.as_ref() {
            struct_ser.serialize_field("mutation", v)?;
        }
        if !self.title.is_empty() {
            struct_ser.serialize_field("title", &self.title)?;
        }
        if !self.category.is_empty() {
            struct_ser.serialize_field("category", &self.category)?;
        }
        if !self.priority.is_empty() {
            struct_ser.serialize_field("priority", &self.priority)?;
        }
        if !self.status.is_empty() {
            struct_ser.serialize_field("status", &self.status)?;
        }
        if !self.details.is_empty() {
            struct_ser.serialize_field("details", &self.details)?;
        }
        if !self.tags.is_empty() {
            struct_ser.serialize_field("tags", &self.tags)?;
        }
        if self.up_next {
            struct_ser.serialize_field("upNext", &self.up_next)?;
        }
        if !self.blocked_by.is_empty() {
            struct_ser.serialize_field("blockedBy", &self.blocked_by)?;
        }
        if let Some(v) = self.transfer.as_ref() {
            struct_ser.serialize_field("transfer", v)?;
        }
        if let Some(v) = self.created_by.as_ref() {
            struct_ser.serialize_field("createdBy", v)?;
        }
        if let Some(v) = self.group.as_ref() {
            struct_ser.serialize_field("group", v)?;
        }
        if let Some(v) = self.milestone.as_ref() {
            struct_ser.serialize_field("milestone", v)?;
        }
        if let Some(v) = self.due_on.as_ref() {
            struct_ser.serialize_field("dueOn", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceCreateRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "mutation",
            "title",
            "category",
            "priority",
            "status",
            "details",
            "tags",
            "up_next",
            "upNext",
            "blocked_by",
            "blockedBy",
            "transfer",
            "created_by",
            "createdBy",
            "group",
            "milestone",
            "due_on",
            "dueOn",
        ];

        enum GeneratedField {
            ConnectionId,
            Mutation,
            Title,
            Category,
            Priority,
            Status,
            Details,
            Tags,
            UpNext,
            BlockedBy,
            Transfer,
            CreatedBy,
            Group,
            Milestone,
            DueOn,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "mutation" => Ok(GeneratedField::Mutation),
                            "title" => Ok(GeneratedField::Title),
                            "category" => Ok(GeneratedField::Category),
                            "priority" => Ok(GeneratedField::Priority),
                            "status" => Ok(GeneratedField::Status),
                            "details" => Ok(GeneratedField::Details),
                            "tags" => Ok(GeneratedField::Tags),
                            "upNext" | "up_next" => Ok(GeneratedField::UpNext),
                            "blockedBy" | "blocked_by" => Ok(GeneratedField::BlockedBy),
                            "transfer" => Ok(GeneratedField::Transfer),
                            "createdBy" | "created_by" => Ok(GeneratedField::CreatedBy),
                            "group" => Ok(GeneratedField::Group),
                            "milestone" => Ok(GeneratedField::Milestone),
                            "dueOn" | "due_on" => Ok(GeneratedField::DueOn),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceCreateRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceCreateRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceCreateRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut mutation__ = None;
                let mut title__ = None;
                let mut category__ = None;
                let mut priority__ = None;
                let mut status__ = None;
                let mut details__ = None;
                let mut tags__ = None;
                let mut up_next__ = None;
                let mut blocked_by__ = None;
                let mut transfer__ = None;
                let mut created_by__ = None;
                let mut group__ = None;
                let mut milestone__ = None;
                let mut due_on__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Mutation => {
                            if mutation__.is_some() {
                                return Err(serde::de::Error::duplicate_field("mutation"));
                            }
                            mutation__ = map_.next_value()?;
                        }
                        GeneratedField::Title => {
                            if title__.is_some() {
                                return Err(serde::de::Error::duplicate_field("title"));
                            }
                            title__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Category => {
                            if category__.is_some() {
                                return Err(serde::de::Error::duplicate_field("category"));
                            }
                            category__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Priority => {
                            if priority__.is_some() {
                                return Err(serde::de::Error::duplicate_field("priority"));
                            }
                            priority__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Status => {
                            if status__.is_some() {
                                return Err(serde::de::Error::duplicate_field("status"));
                            }
                            status__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Details => {
                            if details__.is_some() {
                                return Err(serde::de::Error::duplicate_field("details"));
                            }
                            details__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Tags => {
                            if tags__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tags"));
                            }
                            tags__ = Some(map_.next_value()?);
                        }
                        GeneratedField::UpNext => {
                            if up_next__.is_some() {
                                return Err(serde::de::Error::duplicate_field("upNext"));
                            }
                            up_next__ = Some(map_.next_value()?);
                        }
                        GeneratedField::BlockedBy => {
                            if blocked_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("blockedBy"));
                            }
                            blocked_by__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Transfer => {
                            if transfer__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transfer"));
                            }
                            transfer__ = map_.next_value()?;
                        }
                        GeneratedField::CreatedBy => {
                            if created_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdBy"));
                            }
                            created_by__ = map_.next_value()?;
                        }
                        GeneratedField::Group => {
                            if group__.is_some() {
                                return Err(serde::de::Error::duplicate_field("group"));
                            }
                            group__ = map_.next_value()?;
                        }
                        GeneratedField::Milestone => {
                            if milestone__.is_some() {
                                return Err(serde::de::Error::duplicate_field("milestone"));
                            }
                            milestone__ = map_.next_value()?;
                        }
                        GeneratedField::DueOn => {
                            if due_on__.is_some() {
                                return Err(serde::de::Error::duplicate_field("dueOn"));
                            }
                            due_on__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceCreateRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    mutation: mutation__,
                    title: title__.unwrap_or_default(),
                    category: category__.unwrap_or_default(),
                    priority: priority__.unwrap_or_default(),
                    status: status__.unwrap_or_default(),
                    details: details__.unwrap_or_default(),
                    tags: tags__.unwrap_or_default(),
                    up_next: up_next__.unwrap_or_default(),
                    blocked_by: blocked_by__.unwrap_or_default(),
                    transfer: transfer__,
                    created_by: created_by__,
                    group: group__,
                    milestone: milestone__,
                    due_on: due_on__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceCreateRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceDeleteAttachmentRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.attachment_id.is_empty() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceDeleteAttachmentRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.attachment_id.is_empty() {
            struct_ser.serialize_field("attachmentId", &self.attachment_id)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceDeleteAttachmentRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "attachment_id",
            "attachmentId",
            "now",
        ];

        enum GeneratedField {
            Ticket,
            AttachmentId,
            Now,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "attachmentId" | "attachment_id" => Ok(GeneratedField::AttachmentId),
                            "now" => Ok(GeneratedField::Now),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceDeleteAttachmentRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceDeleteAttachmentRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceDeleteAttachmentRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut attachment_id__ = None;
                let mut now__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::AttachmentId => {
                            if attachment_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachmentId"));
                            }
                            attachment_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceDeleteAttachmentRequest {
                    ticket: ticket__,
                    attachment_id: attachment_id__.unwrap_or_default(),
                    now: now__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceDeleteAttachmentRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceDescribeRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceDescribeRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceDescribeRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
        ];

        enum GeneratedField {
            ConnectionId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceDescribeRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceDescribeRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceDescribeRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceDescribeRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceDescribeRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceDescription {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.features.is_empty() {
            len += 1;
        }
        if !self.query_fields.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceDescription", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.features.is_empty() {
            struct_ser.serialize_field("features", &self.features)?;
        }
        if !self.query_fields.is_empty() {
            struct_ser.serialize_field("queryFields", &self.query_fields)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceDescription {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "features",
            "query_fields",
            "queryFields",
        ];

        enum GeneratedField {
            ConnectionId,
            Features,
            QueryFields,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "features" => Ok(GeneratedField::Features),
                            "queryFields" | "query_fields" => Ok(GeneratedField::QueryFields),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceDescription;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceDescription")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceDescription, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut features__ = None;
                let mut query_fields__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Features => {
                            if features__.is_some() {
                                return Err(serde::de::Error::duplicate_field("features"));
                            }
                            features__ = Some(map_.next_value()?);
                        }
                        GeneratedField::QueryFields => {
                            if query_fields__.is_some() {
                                return Err(serde::de::Error::duplicate_field("queryFields"));
                            }
                            query_fields__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceDescription {
                    connection_id: connection_id__.unwrap_or_default(),
                    features: features__.unwrap_or_default(),
                    query_fields: query_fields__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceDescription", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceEditNoteRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.note.is_some() {
            len += 1;
        }
        if self.kind.is_some() {
            len += 1;
        }
        if self.text.is_some() {
            len += 1;
        }
        if self.summary.is_some() {
            len += 1;
        }
        if self.confidence.is_some() {
            len += 1;
        }
        if self.actor.is_some() {
            len += 1;
        }
        if self.allow_feedback_prompt_edit {
            len += 1;
        }
        if self.response_to.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceEditNoteRequest", len)?;
        if let Some(v) = self.note.as_ref() {
            struct_ser.serialize_field("note", v)?;
        }
        if let Some(v) = self.kind.as_ref() {
            struct_ser.serialize_field("kind", v)?;
        }
        if let Some(v) = self.text.as_ref() {
            struct_ser.serialize_field("text", v)?;
        }
        if let Some(v) = self.summary.as_ref() {
            struct_ser.serialize_field("summary", v)?;
        }
        if let Some(v) = self.confidence.as_ref() {
            struct_ser.serialize_field("confidence", v)?;
        }
        if let Some(v) = self.actor.as_ref() {
            struct_ser.serialize_field("actor", v)?;
        }
        if self.allow_feedback_prompt_edit {
            struct_ser.serialize_field("allowFeedbackPromptEdit", &self.allow_feedback_prompt_edit)?;
        }
        if let Some(v) = self.response_to.as_ref() {
            struct_ser.serialize_field("responseTo", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceEditNoteRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "note",
            "kind",
            "text",
            "summary",
            "confidence",
            "actor",
            "allow_feedback_prompt_edit",
            "allowFeedbackPromptEdit",
            "response_to",
            "responseTo",
        ];

        enum GeneratedField {
            Note,
            Kind,
            Text,
            Summary,
            Confidence,
            Actor,
            AllowFeedbackPromptEdit,
            ResponseTo,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "note" => Ok(GeneratedField::Note),
                            "kind" => Ok(GeneratedField::Kind),
                            "text" => Ok(GeneratedField::Text),
                            "summary" => Ok(GeneratedField::Summary),
                            "confidence" => Ok(GeneratedField::Confidence),
                            "actor" => Ok(GeneratedField::Actor),
                            "allowFeedbackPromptEdit" | "allow_feedback_prompt_edit" => Ok(GeneratedField::AllowFeedbackPromptEdit),
                            "responseTo" | "response_to" => Ok(GeneratedField::ResponseTo),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceEditNoteRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceEditNoteRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceEditNoteRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut note__ = None;
                let mut kind__ = None;
                let mut text__ = None;
                let mut summary__ = None;
                let mut confidence__ = None;
                let mut actor__ = None;
                let mut allow_feedback_prompt_edit__ = None;
                let mut response_to__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Note => {
                            if note__.is_some() {
                                return Err(serde::de::Error::duplicate_field("note"));
                            }
                            note__ = map_.next_value()?;
                        }
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = map_.next_value()?;
                        }
                        GeneratedField::Text => {
                            if text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("text"));
                            }
                            text__ = map_.next_value()?;
                        }
                        GeneratedField::Summary => {
                            if summary__.is_some() {
                                return Err(serde::de::Error::duplicate_field("summary"));
                            }
                            summary__ = map_.next_value()?;
                        }
                        GeneratedField::Confidence => {
                            if confidence__.is_some() {
                                return Err(serde::de::Error::duplicate_field("confidence"));
                            }
                            confidence__ = map_.next_value()?;
                        }
                        GeneratedField::Actor => {
                            if actor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("actor"));
                            }
                            actor__ = map_.next_value()?;
                        }
                        GeneratedField::AllowFeedbackPromptEdit => {
                            if allow_feedback_prompt_edit__.is_some() {
                                return Err(serde::de::Error::duplicate_field("allowFeedbackPromptEdit"));
                            }
                            allow_feedback_prompt_edit__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ResponseTo => {
                            if response_to__.is_some() {
                                return Err(serde::de::Error::duplicate_field("responseTo"));
                            }
                            response_to__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceEditNoteRequest {
                    note: note__,
                    kind: kind__,
                    text: text__,
                    summary: summary__,
                    confidence: confidence__,
                    actor: actor__,
                    allow_feedback_prompt_edit: allow_feedback_prompt_edit__.unwrap_or_default(),
                    response_to: response_to__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceEditNoteRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceEvidence {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.id.is_empty() {
            len += 1;
        }
        if !self.filename.is_empty() {
            len += 1;
        }
        if !self.created_at.is_empty() {
            len += 1;
        }
        if self.upload.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceEvidence", len)?;
        if !self.id.is_empty() {
            struct_ser.serialize_field("id", &self.id)?;
        }
        if !self.filename.is_empty() {
            struct_ser.serialize_field("filename", &self.filename)?;
        }
        if !self.created_at.is_empty() {
            struct_ser.serialize_field("createdAt", &self.created_at)?;
        }
        if let Some(v) = self.upload.as_ref() {
            struct_ser.serialize_field("upload", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceEvidence {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "filename",
            "created_at",
            "createdAt",
            "upload",
        ];

        enum GeneratedField {
            Id,
            Filename,
            CreatedAt,
            Upload,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "filename" => Ok(GeneratedField::Filename),
                            "createdAt" | "created_at" => Ok(GeneratedField::CreatedAt),
                            "upload" => Ok(GeneratedField::Upload),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceEvidence;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceEvidence")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceEvidence, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut filename__ = None;
                let mut created_at__ = None;
                let mut upload__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Filename => {
                            if filename__.is_some() {
                                return Err(serde::de::Error::duplicate_field("filename"));
                            }
                            filename__ = Some(map_.next_value()?);
                        }
                        GeneratedField::CreatedAt => {
                            if created_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdAt"));
                            }
                            created_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Upload => {
                            if upload__.is_some() {
                                return Err(serde::de::Error::duplicate_field("upload"));
                            }
                            upload__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceEvidence {
                    id: id__.unwrap_or_default(),
                    filename: filename__.unwrap_or_default(),
                    created_at: created_at__.unwrap_or_default(),
                    upload: upload__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceEvidence", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceFeedback {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.target.is_empty() {
            len += 1;
        }
        if self.rating.is_some() {
            len += 1;
        }
        if self.explanation.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceFeedback", len)?;
        if !self.target.is_empty() {
            struct_ser.serialize_field("target", &self.target)?;
        }
        if let Some(v) = self.rating.as_ref() {
            struct_ser.serialize_field("rating", v)?;
        }
        if let Some(v) = self.explanation.as_ref() {
            struct_ser.serialize_field("explanation", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceFeedback {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "target",
            "rating",
            "explanation",
        ];

        enum GeneratedField {
            Target,
            Rating,
            Explanation,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "target" => Ok(GeneratedField::Target),
                            "rating" => Ok(GeneratedField::Rating),
                            "explanation" => Ok(GeneratedField::Explanation),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceFeedback;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceFeedback")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceFeedback, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut target__ = None;
                let mut rating__ = None;
                let mut explanation__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Target => {
                            if target__.is_some() {
                                return Err(serde::de::Error::duplicate_field("target"));
                            }
                            target__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Rating => {
                            if rating__.is_some() {
                                return Err(serde::de::Error::duplicate_field("rating"));
                            }
                            rating__ = map_.next_value()?;
                        }
                        GeneratedField::Explanation => {
                            if explanation__.is_some() {
                                return Err(serde::de::Error::duplicate_field("explanation"));
                            }
                            explanation__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceFeedback {
                    target: target__.unwrap_or_default(),
                    rating: rating__,
                    explanation: explanation__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceFeedback", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceFeedbackRecord {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.slug.is_empty() {
            len += 1;
        }
        if !self.note_id.is_empty() {
            len += 1;
        }
        if self.feedback.is_some() {
            len += 1;
        }
        if self.rater.is_some() {
            len += 1;
        }
        if !self.created_at.is_empty() {
            len += 1;
        }
        if !self.edited_at.is_empty() {
            len += 1;
        }
        if self.legacy {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceFeedbackRecord", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.slug.is_empty() {
            struct_ser.serialize_field("slug", &self.slug)?;
        }
        if !self.note_id.is_empty() {
            struct_ser.serialize_field("noteId", &self.note_id)?;
        }
        if let Some(v) = self.feedback.as_ref() {
            struct_ser.serialize_field("feedback", v)?;
        }
        if let Some(v) = self.rater.as_ref() {
            struct_ser.serialize_field("rater", v)?;
        }
        if !self.created_at.is_empty() {
            struct_ser.serialize_field("createdAt", &self.created_at)?;
        }
        if !self.edited_at.is_empty() {
            struct_ser.serialize_field("editedAt", &self.edited_at)?;
        }
        if self.legacy {
            struct_ser.serialize_field("legacy", &self.legacy)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceFeedbackRecord {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "slug",
            "note_id",
            "noteId",
            "feedback",
            "rater",
            "created_at",
            "createdAt",
            "edited_at",
            "editedAt",
            "legacy",
        ];

        enum GeneratedField {
            Ticket,
            Slug,
            NoteId,
            Feedback,
            Rater,
            CreatedAt,
            EditedAt,
            Legacy,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "slug" => Ok(GeneratedField::Slug),
                            "noteId" | "note_id" => Ok(GeneratedField::NoteId),
                            "feedback" => Ok(GeneratedField::Feedback),
                            "rater" => Ok(GeneratedField::Rater),
                            "createdAt" | "created_at" => Ok(GeneratedField::CreatedAt),
                            "editedAt" | "edited_at" => Ok(GeneratedField::EditedAt),
                            "legacy" => Ok(GeneratedField::Legacy),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceFeedbackRecord;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceFeedbackRecord")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceFeedbackRecord, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut slug__ = None;
                let mut note_id__ = None;
                let mut feedback__ = None;
                let mut rater__ = None;
                let mut created_at__ = None;
                let mut edited_at__ = None;
                let mut legacy__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Slug => {
                            if slug__.is_some() {
                                return Err(serde::de::Error::duplicate_field("slug"));
                            }
                            slug__ = Some(map_.next_value()?);
                        }
                        GeneratedField::NoteId => {
                            if note_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("noteId"));
                            }
                            note_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Feedback => {
                            if feedback__.is_some() {
                                return Err(serde::de::Error::duplicate_field("feedback"));
                            }
                            feedback__ = map_.next_value()?;
                        }
                        GeneratedField::Rater => {
                            if rater__.is_some() {
                                return Err(serde::de::Error::duplicate_field("rater"));
                            }
                            rater__ = map_.next_value()?;
                        }
                        GeneratedField::CreatedAt => {
                            if created_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdAt"));
                            }
                            created_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::EditedAt => {
                            if edited_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("editedAt"));
                            }
                            edited_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Legacy => {
                            if legacy__.is_some() {
                                return Err(serde::de::Error::duplicate_field("legacy"));
                            }
                            legacy__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceFeedbackRecord {
                    ticket: ticket__,
                    slug: slug__.unwrap_or_default(),
                    note_id: note_id__.unwrap_or_default(),
                    feedback: feedback__,
                    rater: rater__,
                    created_at: created_at__.unwrap_or_default(),
                    edited_at: edited_at__.unwrap_or_default(),
                    legacy: legacy__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceFeedbackRecord", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceFeedbackRecords {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.records.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceFeedbackRecords", len)?;
        if !self.records.is_empty() {
            struct_ser.serialize_field("records", &self.records)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceFeedbackRecords {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "records",
        ];

        enum GeneratedField {
            Records,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "records" => Ok(GeneratedField::Records),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceFeedbackRecords;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceFeedbackRecords")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceFeedbackRecords, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut records__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Records => {
                            if records__.is_some() {
                                return Err(serde::de::Error::duplicate_field("records"));
                            }
                            records__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceFeedbackRecords {
                    records: records__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceFeedbackRecords", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceFilters {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.status.is_some() {
            len += 1;
        }
        if self.collection.is_some() {
            len += 1;
        }
        if self.priority.is_some() {
            len += 1;
        }
        if self.category.is_some() {
            len += 1;
        }
        if !self.tags.is_empty() {
            len += 1;
        }
        if self.text.is_some() {
            len += 1;
        }
        if self.up_next_only {
            len += 1;
        }
        if self.open_only {
            len += 1;
        }
        if self.close_reason.is_some() {
            len += 1;
        }
        if self.closed.is_some() {
            len += 1;
        }
        if self.assignee.is_some() {
            len += 1;
        }
        if self.review_requested.is_some() {
            len += 1;
        }
        if self.review_by.is_some() {
            len += 1;
        }
        if self.needs_review.is_some() {
            len += 1;
        }
        if self.ai_created.is_some() {
            len += 1;
        }
        if self.claimed.is_some() {
            len += 1;
        }
        if self.blocked.is_some() {
            len += 1;
        }
        if self.group.is_some() {
            len += 1;
        }
        if !self.group_ids.is_empty() {
            len += 1;
        }
        if self.has_group.is_some() {
            len += 1;
        }
        if self.created_after.is_some() {
            len += 1;
        }
        if self.created_before.is_some() {
            len += 1;
        }
        if self.updated_after.is_some() {
            len += 1;
        }
        if self.updated_before.is_some() {
            len += 1;
        }
        if self.completed_after.is_some() {
            len += 1;
        }
        if self.completed_before.is_some() {
            len += 1;
        }
        if self.verified_after.is_some() {
            len += 1;
        }
        if self.verified_before.is_some() {
            len += 1;
        }
        if self.has_attachment.is_some() {
            len += 1;
        }
        if self.has_media_annotation.is_some() {
            len += 1;
        }
        if !self.attachment_patterns.is_empty() {
            len += 1;
        }
        if self.min_confidence.is_some() {
            len += 1;
        }
        if self.max_confidence.is_some() {
            len += 1;
        }
        if self.sort.is_some() {
            len += 1;
        }
        if self.descending {
            len += 1;
        }
        if self.milestone_ids.is_some() {
            len += 1;
        }
        if self.has_milestone.is_some() {
            len += 1;
        }
        if self.due_before.is_some() {
            len += 1;
        }
        if !self.due_milestone_ids.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceFilters", len)?;
        if let Some(v) = self.status.as_ref() {
            struct_ser.serialize_field("status", v)?;
        }
        if let Some(v) = self.collection.as_ref() {
            struct_ser.serialize_field("collection", v)?;
        }
        if let Some(v) = self.priority.as_ref() {
            struct_ser.serialize_field("priority", v)?;
        }
        if let Some(v) = self.category.as_ref() {
            struct_ser.serialize_field("category", v)?;
        }
        if !self.tags.is_empty() {
            struct_ser.serialize_field("tags", &self.tags)?;
        }
        if let Some(v) = self.text.as_ref() {
            struct_ser.serialize_field("text", v)?;
        }
        if self.up_next_only {
            struct_ser.serialize_field("upNextOnly", &self.up_next_only)?;
        }
        if self.open_only {
            struct_ser.serialize_field("openOnly", &self.open_only)?;
        }
        if let Some(v) = self.close_reason.as_ref() {
            struct_ser.serialize_field("closeReason", v)?;
        }
        if let Some(v) = self.closed.as_ref() {
            struct_ser.serialize_field("closed", v)?;
        }
        if let Some(v) = self.assignee.as_ref() {
            struct_ser.serialize_field("assignee", v)?;
        }
        if let Some(v) = self.review_requested.as_ref() {
            struct_ser.serialize_field("reviewRequested", v)?;
        }
        if let Some(v) = self.review_by.as_ref() {
            struct_ser.serialize_field("reviewBy", v)?;
        }
        if let Some(v) = self.needs_review.as_ref() {
            struct_ser.serialize_field("needsReview", v)?;
        }
        if let Some(v) = self.ai_created.as_ref() {
            struct_ser.serialize_field("aiCreated", v)?;
        }
        if let Some(v) = self.claimed.as_ref() {
            struct_ser.serialize_field("claimed", v)?;
        }
        if let Some(v) = self.blocked.as_ref() {
            struct_ser.serialize_field("blocked", v)?;
        }
        if let Some(v) = self.group.as_ref() {
            struct_ser.serialize_field("group", v)?;
        }
        if !self.group_ids.is_empty() {
            struct_ser.serialize_field("groupIds", &self.group_ids)?;
        }
        if let Some(v) = self.has_group.as_ref() {
            struct_ser.serialize_field("hasGroup", v)?;
        }
        if let Some(v) = self.created_after.as_ref() {
            struct_ser.serialize_field("createdAfter", v)?;
        }
        if let Some(v) = self.created_before.as_ref() {
            struct_ser.serialize_field("createdBefore", v)?;
        }
        if let Some(v) = self.updated_after.as_ref() {
            struct_ser.serialize_field("updatedAfter", v)?;
        }
        if let Some(v) = self.updated_before.as_ref() {
            struct_ser.serialize_field("updatedBefore", v)?;
        }
        if let Some(v) = self.completed_after.as_ref() {
            struct_ser.serialize_field("completedAfter", v)?;
        }
        if let Some(v) = self.completed_before.as_ref() {
            struct_ser.serialize_field("completedBefore", v)?;
        }
        if let Some(v) = self.verified_after.as_ref() {
            struct_ser.serialize_field("verifiedAfter", v)?;
        }
        if let Some(v) = self.verified_before.as_ref() {
            struct_ser.serialize_field("verifiedBefore", v)?;
        }
        if let Some(v) = self.has_attachment.as_ref() {
            struct_ser.serialize_field("hasAttachment", v)?;
        }
        if let Some(v) = self.has_media_annotation.as_ref() {
            struct_ser.serialize_field("hasMediaAnnotation", v)?;
        }
        if !self.attachment_patterns.is_empty() {
            struct_ser.serialize_field("attachmentPatterns", &self.attachment_patterns)?;
        }
        if let Some(v) = self.min_confidence.as_ref() {
            struct_ser.serialize_field("minConfidence", v)?;
        }
        if let Some(v) = self.max_confidence.as_ref() {
            struct_ser.serialize_field("maxConfidence", v)?;
        }
        if let Some(v) = self.sort.as_ref() {
            struct_ser.serialize_field("sort", v)?;
        }
        if self.descending {
            struct_ser.serialize_field("descending", &self.descending)?;
        }
        if let Some(v) = self.milestone_ids.as_ref() {
            struct_ser.serialize_field("milestoneIds", v)?;
        }
        if let Some(v) = self.has_milestone.as_ref() {
            struct_ser.serialize_field("hasMilestone", v)?;
        }
        if let Some(v) = self.due_before.as_ref() {
            struct_ser.serialize_field("dueBefore", v)?;
        }
        if !self.due_milestone_ids.is_empty() {
            struct_ser.serialize_field("dueMilestoneIds", &self.due_milestone_ids)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceFilters {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "status",
            "collection",
            "priority",
            "category",
            "tags",
            "text",
            "up_next_only",
            "upNextOnly",
            "open_only",
            "openOnly",
            "close_reason",
            "closeReason",
            "closed",
            "assignee",
            "review_requested",
            "reviewRequested",
            "review_by",
            "reviewBy",
            "needs_review",
            "needsReview",
            "ai_created",
            "aiCreated",
            "claimed",
            "blocked",
            "group",
            "group_ids",
            "groupIds",
            "has_group",
            "hasGroup",
            "created_after",
            "createdAfter",
            "created_before",
            "createdBefore",
            "updated_after",
            "updatedAfter",
            "updated_before",
            "updatedBefore",
            "completed_after",
            "completedAfter",
            "completed_before",
            "completedBefore",
            "verified_after",
            "verifiedAfter",
            "verified_before",
            "verifiedBefore",
            "has_attachment",
            "hasAttachment",
            "has_media_annotation",
            "hasMediaAnnotation",
            "attachment_patterns",
            "attachmentPatterns",
            "min_confidence",
            "minConfidence",
            "max_confidence",
            "maxConfidence",
            "sort",
            "descending",
            "milestone_ids",
            "milestoneIds",
            "has_milestone",
            "hasMilestone",
            "due_before",
            "dueBefore",
            "due_milestone_ids",
            "dueMilestoneIds",
        ];

        enum GeneratedField {
            Status,
            Collection,
            Priority,
            Category,
            Tags,
            Text,
            UpNextOnly,
            OpenOnly,
            CloseReason,
            Closed,
            Assignee,
            ReviewRequested,
            ReviewBy,
            NeedsReview,
            AiCreated,
            Claimed,
            Blocked,
            Group,
            GroupIds,
            HasGroup,
            CreatedAfter,
            CreatedBefore,
            UpdatedAfter,
            UpdatedBefore,
            CompletedAfter,
            CompletedBefore,
            VerifiedAfter,
            VerifiedBefore,
            HasAttachment,
            HasMediaAnnotation,
            AttachmentPatterns,
            MinConfidence,
            MaxConfidence,
            Sort,
            Descending,
            MilestoneIds,
            HasMilestone,
            DueBefore,
            DueMilestoneIds,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "status" => Ok(GeneratedField::Status),
                            "collection" => Ok(GeneratedField::Collection),
                            "priority" => Ok(GeneratedField::Priority),
                            "category" => Ok(GeneratedField::Category),
                            "tags" => Ok(GeneratedField::Tags),
                            "text" => Ok(GeneratedField::Text),
                            "upNextOnly" | "up_next_only" => Ok(GeneratedField::UpNextOnly),
                            "openOnly" | "open_only" => Ok(GeneratedField::OpenOnly),
                            "closeReason" | "close_reason" => Ok(GeneratedField::CloseReason),
                            "closed" => Ok(GeneratedField::Closed),
                            "assignee" => Ok(GeneratedField::Assignee),
                            "reviewRequested" | "review_requested" => Ok(GeneratedField::ReviewRequested),
                            "reviewBy" | "review_by" => Ok(GeneratedField::ReviewBy),
                            "needsReview" | "needs_review" => Ok(GeneratedField::NeedsReview),
                            "aiCreated" | "ai_created" => Ok(GeneratedField::AiCreated),
                            "claimed" => Ok(GeneratedField::Claimed),
                            "blocked" => Ok(GeneratedField::Blocked),
                            "group" => Ok(GeneratedField::Group),
                            "groupIds" | "group_ids" => Ok(GeneratedField::GroupIds),
                            "hasGroup" | "has_group" => Ok(GeneratedField::HasGroup),
                            "createdAfter" | "created_after" => Ok(GeneratedField::CreatedAfter),
                            "createdBefore" | "created_before" => Ok(GeneratedField::CreatedBefore),
                            "updatedAfter" | "updated_after" => Ok(GeneratedField::UpdatedAfter),
                            "updatedBefore" | "updated_before" => Ok(GeneratedField::UpdatedBefore),
                            "completedAfter" | "completed_after" => Ok(GeneratedField::CompletedAfter),
                            "completedBefore" | "completed_before" => Ok(GeneratedField::CompletedBefore),
                            "verifiedAfter" | "verified_after" => Ok(GeneratedField::VerifiedAfter),
                            "verifiedBefore" | "verified_before" => Ok(GeneratedField::VerifiedBefore),
                            "hasAttachment" | "has_attachment" => Ok(GeneratedField::HasAttachment),
                            "hasMediaAnnotation" | "has_media_annotation" => Ok(GeneratedField::HasMediaAnnotation),
                            "attachmentPatterns" | "attachment_patterns" => Ok(GeneratedField::AttachmentPatterns),
                            "minConfidence" | "min_confidence" => Ok(GeneratedField::MinConfidence),
                            "maxConfidence" | "max_confidence" => Ok(GeneratedField::MaxConfidence),
                            "sort" => Ok(GeneratedField::Sort),
                            "descending" => Ok(GeneratedField::Descending),
                            "milestoneIds" | "milestone_ids" => Ok(GeneratedField::MilestoneIds),
                            "hasMilestone" | "has_milestone" => Ok(GeneratedField::HasMilestone),
                            "dueBefore" | "due_before" => Ok(GeneratedField::DueBefore),
                            "dueMilestoneIds" | "due_milestone_ids" => Ok(GeneratedField::DueMilestoneIds),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceFilters;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceFilters")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceFilters, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut status__ = None;
                let mut collection__ = None;
                let mut priority__ = None;
                let mut category__ = None;
                let mut tags__ = None;
                let mut text__ = None;
                let mut up_next_only__ = None;
                let mut open_only__ = None;
                let mut close_reason__ = None;
                let mut closed__ = None;
                let mut assignee__ = None;
                let mut review_requested__ = None;
                let mut review_by__ = None;
                let mut needs_review__ = None;
                let mut ai_created__ = None;
                let mut claimed__ = None;
                let mut blocked__ = None;
                let mut group__ = None;
                let mut group_ids__ = None;
                let mut has_group__ = None;
                let mut created_after__ = None;
                let mut created_before__ = None;
                let mut updated_after__ = None;
                let mut updated_before__ = None;
                let mut completed_after__ = None;
                let mut completed_before__ = None;
                let mut verified_after__ = None;
                let mut verified_before__ = None;
                let mut has_attachment__ = None;
                let mut has_media_annotation__ = None;
                let mut attachment_patterns__ = None;
                let mut min_confidence__ = None;
                let mut max_confidence__ = None;
                let mut sort__ = None;
                let mut descending__ = None;
                let mut milestone_ids__ = None;
                let mut has_milestone__ = None;
                let mut due_before__ = None;
                let mut due_milestone_ids__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Status => {
                            if status__.is_some() {
                                return Err(serde::de::Error::duplicate_field("status"));
                            }
                            status__ = map_.next_value()?;
                        }
                        GeneratedField::Collection => {
                            if collection__.is_some() {
                                return Err(serde::de::Error::duplicate_field("collection"));
                            }
                            collection__ = map_.next_value()?;
                        }
                        GeneratedField::Priority => {
                            if priority__.is_some() {
                                return Err(serde::de::Error::duplicate_field("priority"));
                            }
                            priority__ = map_.next_value()?;
                        }
                        GeneratedField::Category => {
                            if category__.is_some() {
                                return Err(serde::de::Error::duplicate_field("category"));
                            }
                            category__ = map_.next_value()?;
                        }
                        GeneratedField::Tags => {
                            if tags__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tags"));
                            }
                            tags__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Text => {
                            if text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("text"));
                            }
                            text__ = map_.next_value()?;
                        }
                        GeneratedField::UpNextOnly => {
                            if up_next_only__.is_some() {
                                return Err(serde::de::Error::duplicate_field("upNextOnly"));
                            }
                            up_next_only__ = Some(map_.next_value()?);
                        }
                        GeneratedField::OpenOnly => {
                            if open_only__.is_some() {
                                return Err(serde::de::Error::duplicate_field("openOnly"));
                            }
                            open_only__ = Some(map_.next_value()?);
                        }
                        GeneratedField::CloseReason => {
                            if close_reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("closeReason"));
                            }
                            close_reason__ = map_.next_value()?;
                        }
                        GeneratedField::Closed => {
                            if closed__.is_some() {
                                return Err(serde::de::Error::duplicate_field("closed"));
                            }
                            closed__ = map_.next_value()?;
                        }
                        GeneratedField::Assignee => {
                            if assignee__.is_some() {
                                return Err(serde::de::Error::duplicate_field("assignee"));
                            }
                            assignee__ = map_.next_value()?;
                        }
                        GeneratedField::ReviewRequested => {
                            if review_requested__.is_some() {
                                return Err(serde::de::Error::duplicate_field("reviewRequested"));
                            }
                            review_requested__ = map_.next_value()?;
                        }
                        GeneratedField::ReviewBy => {
                            if review_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("reviewBy"));
                            }
                            review_by__ = map_.next_value()?;
                        }
                        GeneratedField::NeedsReview => {
                            if needs_review__.is_some() {
                                return Err(serde::de::Error::duplicate_field("needsReview"));
                            }
                            needs_review__ = map_.next_value()?;
                        }
                        GeneratedField::AiCreated => {
                            if ai_created__.is_some() {
                                return Err(serde::de::Error::duplicate_field("aiCreated"));
                            }
                            ai_created__ = map_.next_value()?;
                        }
                        GeneratedField::Claimed => {
                            if claimed__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimed"));
                            }
                            claimed__ = map_.next_value()?;
                        }
                        GeneratedField::Blocked => {
                            if blocked__.is_some() {
                                return Err(serde::de::Error::duplicate_field("blocked"));
                            }
                            blocked__ = map_.next_value()?;
                        }
                        GeneratedField::Group => {
                            if group__.is_some() {
                                return Err(serde::de::Error::duplicate_field("group"));
                            }
                            group__ = map_.next_value()?;
                        }
                        GeneratedField::GroupIds => {
                            if group_ids__.is_some() {
                                return Err(serde::de::Error::duplicate_field("groupIds"));
                            }
                            group_ids__ = Some(map_.next_value()?);
                        }
                        GeneratedField::HasGroup => {
                            if has_group__.is_some() {
                                return Err(serde::de::Error::duplicate_field("hasGroup"));
                            }
                            has_group__ = map_.next_value()?;
                        }
                        GeneratedField::CreatedAfter => {
                            if created_after__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdAfter"));
                            }
                            created_after__ = map_.next_value()?;
                        }
                        GeneratedField::CreatedBefore => {
                            if created_before__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdBefore"));
                            }
                            created_before__ = map_.next_value()?;
                        }
                        GeneratedField::UpdatedAfter => {
                            if updated_after__.is_some() {
                                return Err(serde::de::Error::duplicate_field("updatedAfter"));
                            }
                            updated_after__ = map_.next_value()?;
                        }
                        GeneratedField::UpdatedBefore => {
                            if updated_before__.is_some() {
                                return Err(serde::de::Error::duplicate_field("updatedBefore"));
                            }
                            updated_before__ = map_.next_value()?;
                        }
                        GeneratedField::CompletedAfter => {
                            if completed_after__.is_some() {
                                return Err(serde::de::Error::duplicate_field("completedAfter"));
                            }
                            completed_after__ = map_.next_value()?;
                        }
                        GeneratedField::CompletedBefore => {
                            if completed_before__.is_some() {
                                return Err(serde::de::Error::duplicate_field("completedBefore"));
                            }
                            completed_before__ = map_.next_value()?;
                        }
                        GeneratedField::VerifiedAfter => {
                            if verified_after__.is_some() {
                                return Err(serde::de::Error::duplicate_field("verifiedAfter"));
                            }
                            verified_after__ = map_.next_value()?;
                        }
                        GeneratedField::VerifiedBefore => {
                            if verified_before__.is_some() {
                                return Err(serde::de::Error::duplicate_field("verifiedBefore"));
                            }
                            verified_before__ = map_.next_value()?;
                        }
                        GeneratedField::HasAttachment => {
                            if has_attachment__.is_some() {
                                return Err(serde::de::Error::duplicate_field("hasAttachment"));
                            }
                            has_attachment__ = map_.next_value()?;
                        }
                        GeneratedField::HasMediaAnnotation => {
                            if has_media_annotation__.is_some() {
                                return Err(serde::de::Error::duplicate_field("hasMediaAnnotation"));
                            }
                            has_media_annotation__ = map_.next_value()?;
                        }
                        GeneratedField::AttachmentPatterns => {
                            if attachment_patterns__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachmentPatterns"));
                            }
                            attachment_patterns__ = Some(map_.next_value()?);
                        }
                        GeneratedField::MinConfidence => {
                            if min_confidence__.is_some() {
                                return Err(serde::de::Error::duplicate_field("minConfidence"));
                            }
                            min_confidence__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::MaxConfidence => {
                            if max_confidence__.is_some() {
                                return Err(serde::de::Error::duplicate_field("maxConfidence"));
                            }
                            max_confidence__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::Sort => {
                            if sort__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sort"));
                            }
                            sort__ = map_.next_value()?;
                        }
                        GeneratedField::Descending => {
                            if descending__.is_some() {
                                return Err(serde::de::Error::duplicate_field("descending"));
                            }
                            descending__ = Some(map_.next_value()?);
                        }
                        GeneratedField::MilestoneIds => {
                            if milestone_ids__.is_some() {
                                return Err(serde::de::Error::duplicate_field("milestoneIds"));
                            }
                            milestone_ids__ = map_.next_value()?;
                        }
                        GeneratedField::HasMilestone => {
                            if has_milestone__.is_some() {
                                return Err(serde::de::Error::duplicate_field("hasMilestone"));
                            }
                            has_milestone__ = map_.next_value()?;
                        }
                        GeneratedField::DueBefore => {
                            if due_before__.is_some() {
                                return Err(serde::de::Error::duplicate_field("dueBefore"));
                            }
                            due_before__ = map_.next_value()?;
                        }
                        GeneratedField::DueMilestoneIds => {
                            if due_milestone_ids__.is_some() {
                                return Err(serde::de::Error::duplicate_field("dueMilestoneIds"));
                            }
                            due_milestone_ids__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceFilters {
                    status: status__,
                    collection: collection__,
                    priority: priority__,
                    category: category__,
                    tags: tags__.unwrap_or_default(),
                    text: text__,
                    up_next_only: up_next_only__.unwrap_or_default(),
                    open_only: open_only__.unwrap_or_default(),
                    close_reason: close_reason__,
                    closed: closed__,
                    assignee: assignee__,
                    review_requested: review_requested__,
                    review_by: review_by__,
                    needs_review: needs_review__,
                    ai_created: ai_created__,
                    claimed: claimed__,
                    blocked: blocked__,
                    group: group__,
                    group_ids: group_ids__.unwrap_or_default(),
                    has_group: has_group__,
                    created_after: created_after__,
                    created_before: created_before__,
                    updated_after: updated_after__,
                    updated_before: updated_before__,
                    completed_after: completed_after__,
                    completed_before: completed_before__,
                    verified_after: verified_after__,
                    verified_before: verified_before__,
                    has_attachment: has_attachment__,
                    has_media_annotation: has_media_annotation__,
                    attachment_patterns: attachment_patterns__.unwrap_or_default(),
                    min_confidence: min_confidence__,
                    max_confidence: max_confidence__,
                    sort: sort__,
                    descending: descending__.unwrap_or_default(),
                    milestone_ids: milestone_ids__,
                    has_milestone: has_milestone__,
                    due_before: due_before__,
                    due_milestone_ids: due_milestone_ids__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceFilters", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceFindTransferRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.operation_id.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceFindTransferRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.operation_id.is_empty() {
            struct_ser.serialize_field("operationId", &self.operation_id)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceFindTransferRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "operation_id",
            "operationId",
        ];

        enum GeneratedField {
            ConnectionId,
            OperationId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "operationId" | "operation_id" => Ok(GeneratedField::OperationId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceFindTransferRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceFindTransferRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceFindTransferRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut operation_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::OperationId => {
                            if operation_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("operationId"));
                            }
                            operation_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceFindTransferRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    operation_id: operation_id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceFindTransferRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceFreehand {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.points.is_empty() {
            len += 1;
        }
        if self.closed.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceFreehand", len)?;
        if !self.points.is_empty() {
            struct_ser.serialize_field("points", &self.points)?;
        }
        if let Some(v) = self.closed.as_ref() {
            struct_ser.serialize_field("closed", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceFreehand {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "points",
            "closed",
        ];

        enum GeneratedField {
            Points,
            Closed,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "points" => Ok(GeneratedField::Points),
                            "closed" => Ok(GeneratedField::Closed),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceFreehand;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceFreehand")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceFreehand, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut points__ = None;
                let mut closed__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Points => {
                            if points__.is_some() {
                                return Err(serde::de::Error::duplicate_field("points"));
                            }
                            points__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Closed => {
                            if closed__.is_some() {
                                return Err(serde::de::Error::duplicate_field("closed"));
                            }
                            closed__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceFreehand {
                    points: points__.unwrap_or_default(),
                    closed: closed__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceFreehand", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceGetAttachmentRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.attachment_id.is_empty() {
            len += 1;
        }
        if self.original {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceGetAttachmentRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.attachment_id.is_empty() {
            struct_ser.serialize_field("attachmentId", &self.attachment_id)?;
        }
        if self.original {
            struct_ser.serialize_field("original", &self.original)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceGetAttachmentRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "attachment_id",
            "attachmentId",
            "original",
        ];

        enum GeneratedField {
            Ticket,
            AttachmentId,
            Original,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "attachmentId" | "attachment_id" => Ok(GeneratedField::AttachmentId),
                            "original" => Ok(GeneratedField::Original),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceGetAttachmentRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceGetAttachmentRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceGetAttachmentRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut attachment_id__ = None;
                let mut original__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::AttachmentId => {
                            if attachment_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachmentId"));
                            }
                            attachment_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Original => {
                            if original__.is_some() {
                                return Err(serde::de::Error::duplicate_field("original"));
                            }
                            original__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceGetAttachmentRequest {
                    ticket: ticket__,
                    attachment_id: attachment_id__.unwrap_or_default(),
                    original: original__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceGetAttachmentRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceGroupDirectory {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.members.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceGroupDirectory", len)?;
        if !self.members.is_empty() {
            struct_ser.serialize_field("members", &self.members)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceGroupDirectory {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "members",
        ];

        enum GeneratedField {
            Members,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "members" => Ok(GeneratedField::Members),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceGroupDirectory;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceGroupDirectory")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceGroupDirectory, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut members__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Members => {
                            if members__.is_some() {
                                return Err(serde::de::Error::duplicate_field("members"));
                            }
                            members__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceGroupDirectory {
                    members: members__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceGroupDirectory", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceGroupMember {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.native_id.is_empty() {
            len += 1;
        }
        if !self.value.is_empty() {
            len += 1;
        }
        if self.live {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceGroupMember", len)?;
        if !self.native_id.is_empty() {
            struct_ser.serialize_field("nativeId", &self.native_id)?;
        }
        if !self.value.is_empty() {
            struct_ser.serialize_field("value", &self.value)?;
        }
        if self.live {
            struct_ser.serialize_field("live", &self.live)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceGroupMember {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "native_id",
            "nativeId",
            "value",
            "live",
        ];

        enum GeneratedField {
            NativeId,
            Value,
            Live,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "nativeId" | "native_id" => Ok(GeneratedField::NativeId),
                            "value" => Ok(GeneratedField::Value),
                            "live" => Ok(GeneratedField::Live),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceGroupMember;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceGroupMember")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceGroupMember, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut native_id__ = None;
                let mut value__ = None;
                let mut live__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::NativeId => {
                            if native_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nativeId"));
                            }
                            native_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Value => {
                            if value__.is_some() {
                                return Err(serde::de::Error::duplicate_field("value"));
                            }
                            value__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Live => {
                            if live__.is_some() {
                                return Err(serde::de::Error::duplicate_field("live"));
                            }
                            live__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceGroupMember {
                    native_id: native_id__.unwrap_or_default(),
                    value: value__.unwrap_or_default(),
                    live: live__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceGroupMember", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceGroupWrite {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.tickets.is_empty() {
            len += 1;
        }
        if self.updated != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceGroupWrite", len)?;
        if !self.tickets.is_empty() {
            struct_ser.serialize_field("tickets", &self.tickets)?;
        }
        if self.updated != 0 {
            struct_ser.serialize_field("updated", ToString::to_string(&self.updated).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceGroupWrite {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "tickets",
            "updated",
        ];

        enum GeneratedField {
            Tickets,
            Updated,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "tickets" => Ok(GeneratedField::Tickets),
                            "updated" => Ok(GeneratedField::Updated),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceGroupWrite;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceGroupWrite")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceGroupWrite, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut tickets__ = None;
                let mut updated__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Tickets => {
                            if tickets__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tickets"));
                            }
                            tickets__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Updated => {
                            if updated__.is_some() {
                                return Err(serde::de::Error::duplicate_field("updated"));
                            }
                            updated__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceGroupWrite {
                    tickets: tickets__.unwrap_or_default(),
                    updated: updated__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceGroupWrite", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceHeader {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.name.is_empty() {
            len += 1;
        }
        if !self.value.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceHeader", len)?;
        if !self.name.is_empty() {
            struct_ser.serialize_field("name", &self.name)?;
        }
        if !self.value.is_empty() {
            struct_ser.serialize_field("value", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.value).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceHeader {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "name",
            "value",
        ];

        enum GeneratedField {
            Name,
            Value,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "name" => Ok(GeneratedField::Name),
                            "value" => Ok(GeneratedField::Value),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceHeader;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceHeader")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceHeader, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut name__ = None;
                let mut value__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Name => {
                            if name__.is_some() {
                                return Err(serde::de::Error::duplicate_field("name"));
                            }
                            name__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Value => {
                            if value__.is_some() {
                                return Err(serde::de::Error::duplicate_field("value"));
                            }
                            value__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceHeader {
                    name: name__.unwrap_or_default(),
                    value: value__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceHeader", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceKeysetItem {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if self.resume.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceKeysetItem", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if let Some(v) = self.resume.as_ref() {
            struct_ser.serialize_field("resume", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceKeysetItem {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "resume",
        ];

        enum GeneratedField {
            Ticket,
            Resume,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "resume" => Ok(GeneratedField::Resume),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceKeysetItem;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceKeysetItem")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceKeysetItem, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut resume__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Resume => {
                            if resume__.is_some() {
                                return Err(serde::de::Error::duplicate_field("resume"));
                            }
                            resume__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceKeysetItem {
                    ticket: ticket__,
                    resume: resume__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceKeysetItem", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceKeysetPage {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.items.is_empty() {
            len += 1;
        }
        if self.exhausted {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceKeysetPage", len)?;
        if !self.items.is_empty() {
            struct_ser.serialize_field("items", &self.items)?;
        }
        if self.exhausted {
            struct_ser.serialize_field("exhausted", &self.exhausted)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceKeysetPage {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "items",
            "exhausted",
        ];

        enum GeneratedField {
            Items,
            Exhausted,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "items" => Ok(GeneratedField::Items),
                            "exhausted" => Ok(GeneratedField::Exhausted),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceKeysetPage;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceKeysetPage")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceKeysetPage, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut items__ = None;
                let mut exhausted__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Items => {
                            if items__.is_some() {
                                return Err(serde::de::Error::duplicate_field("items"));
                            }
                            items__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Exhausted => {
                            if exhausted__.is_some() {
                                return Err(serde::de::Error::duplicate_field("exhausted"));
                            }
                            exhausted__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceKeysetPage {
                    items: items__.unwrap_or_default(),
                    exhausted: exhausted__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceKeysetPage", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceMaybeTicket {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceMaybeTicket", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceMaybeTicket {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
        ];

        enum GeneratedField {
            Ticket,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceMaybeTicket;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceMaybeTicket")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceMaybeTicket, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceMaybeTicket {
                    ticket: ticket__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceMaybeTicket", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceMergeKey {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.title.is_empty() {
            len += 1;
        }
        if !self.created_at.is_empty() {
            len += 1;
        }
        if !self.updated_at.is_empty() {
            len += 1;
        }
        if self.priority_rank != 0 {
            len += 1;
        }
        if self.status_rank != 0 {
            len += 1;
        }
        if self.confidence_rank != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceMergeKey", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.title.is_empty() {
            struct_ser.serialize_field("title", &self.title)?;
        }
        if !self.created_at.is_empty() {
            struct_ser.serialize_field("createdAt", &self.created_at)?;
        }
        if !self.updated_at.is_empty() {
            struct_ser.serialize_field("updatedAt", &self.updated_at)?;
        }
        if self.priority_rank != 0 {
            struct_ser.serialize_field("priorityRank", &self.priority_rank)?;
        }
        if self.status_rank != 0 {
            struct_ser.serialize_field("statusRank", &self.status_rank)?;
        }
        if self.confidence_rank != 0 {
            struct_ser.serialize_field("confidenceRank", &self.confidence_rank)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceMergeKey {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "title",
            "created_at",
            "createdAt",
            "updated_at",
            "updatedAt",
            "priority_rank",
            "priorityRank",
            "status_rank",
            "statusRank",
            "confidence_rank",
            "confidenceRank",
        ];

        enum GeneratedField {
            Ticket,
            Title,
            CreatedAt,
            UpdatedAt,
            PriorityRank,
            StatusRank,
            ConfidenceRank,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "title" => Ok(GeneratedField::Title),
                            "createdAt" | "created_at" => Ok(GeneratedField::CreatedAt),
                            "updatedAt" | "updated_at" => Ok(GeneratedField::UpdatedAt),
                            "priorityRank" | "priority_rank" => Ok(GeneratedField::PriorityRank),
                            "statusRank" | "status_rank" => Ok(GeneratedField::StatusRank),
                            "confidenceRank" | "confidence_rank" => Ok(GeneratedField::ConfidenceRank),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceMergeKey;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceMergeKey")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceMergeKey, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut title__ = None;
                let mut created_at__ = None;
                let mut updated_at__ = None;
                let mut priority_rank__ = None;
                let mut status_rank__ = None;
                let mut confidence_rank__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Title => {
                            if title__.is_some() {
                                return Err(serde::de::Error::duplicate_field("title"));
                            }
                            title__ = Some(map_.next_value()?);
                        }
                        GeneratedField::CreatedAt => {
                            if created_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdAt"));
                            }
                            created_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::UpdatedAt => {
                            if updated_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("updatedAt"));
                            }
                            updated_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::PriorityRank => {
                            if priority_rank__.is_some() {
                                return Err(serde::de::Error::duplicate_field("priorityRank"));
                            }
                            priority_rank__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::StatusRank => {
                            if status_rank__.is_some() {
                                return Err(serde::de::Error::duplicate_field("statusRank"));
                            }
                            status_rank__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::ConfidenceRank => {
                            if confidence_rank__.is_some() {
                                return Err(serde::de::Error::duplicate_field("confidenceRank"));
                            }
                            confidence_rank__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceMergeKey {
                    ticket: ticket__,
                    title: title__.unwrap_or_default(),
                    created_at: created_at__.unwrap_or_default(),
                    updated_at: updated_at__.unwrap_or_default(),
                    priority_rank: priority_rank__.unwrap_or_default(),
                    status_rank: status_rank__.unwrap_or_default(),
                    confidence_rank: confidence_rank__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceMergeKey", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceMutation {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.now.is_empty() {
            len += 1;
        }
        if !self.generated_id.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceMutation", len)?;
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if !self.generated_id.is_empty() {
            struct_ser.serialize_field("generatedId", &self.generated_id)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceMutation {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "now",
            "generated_id",
            "generatedId",
        ];

        enum GeneratedField {
            Now,
            GeneratedId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "now" => Ok(GeneratedField::Now),
                            "generatedId" | "generated_id" => Ok(GeneratedField::GeneratedId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceMutation;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceMutation")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceMutation, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut now__ = None;
                let mut generated_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::GeneratedId => {
                            if generated_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("generatedId"));
                            }
                            generated_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceMutation {
                    now: now__.unwrap_or_default(),
                    generated_id: generated_id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceMutation", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceMutationTiming {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.remote_read_nanos != 0 {
            len += 1;
        }
        if self.token_check_nanos != 0 {
            len += 1;
        }
        if self.remote_write_nanos != 0 {
            len += 1;
        }
        if self.acknowledgement_nanos != 0 {
            len += 1;
        }
        if self.queue_wait_nanos != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceMutationTiming", len)?;
        if self.remote_read_nanos != 0 {
            struct_ser.serialize_field("remoteReadNanos", ToString::to_string(&self.remote_read_nanos).as_str())?;
        }
        if self.token_check_nanos != 0 {
            struct_ser.serialize_field("tokenCheckNanos", ToString::to_string(&self.token_check_nanos).as_str())?;
        }
        if self.remote_write_nanos != 0 {
            struct_ser.serialize_field("remoteWriteNanos", ToString::to_string(&self.remote_write_nanos).as_str())?;
        }
        if self.acknowledgement_nanos != 0 {
            struct_ser.serialize_field("acknowledgementNanos", ToString::to_string(&self.acknowledgement_nanos).as_str())?;
        }
        if self.queue_wait_nanos != 0 {
            struct_ser.serialize_field("queueWaitNanos", ToString::to_string(&self.queue_wait_nanos).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceMutationTiming {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "remote_read_nanos",
            "remoteReadNanos",
            "token_check_nanos",
            "tokenCheckNanos",
            "remote_write_nanos",
            "remoteWriteNanos",
            "acknowledgement_nanos",
            "acknowledgementNanos",
            "queue_wait_nanos",
            "queueWaitNanos",
        ];

        enum GeneratedField {
            RemoteReadNanos,
            TokenCheckNanos,
            RemoteWriteNanos,
            AcknowledgementNanos,
            QueueWaitNanos,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "remoteReadNanos" | "remote_read_nanos" => Ok(GeneratedField::RemoteReadNanos),
                            "tokenCheckNanos" | "token_check_nanos" => Ok(GeneratedField::TokenCheckNanos),
                            "remoteWriteNanos" | "remote_write_nanos" => Ok(GeneratedField::RemoteWriteNanos),
                            "acknowledgementNanos" | "acknowledgement_nanos" => Ok(GeneratedField::AcknowledgementNanos),
                            "queueWaitNanos" | "queue_wait_nanos" => Ok(GeneratedField::QueueWaitNanos),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceMutationTiming;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceMutationTiming")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceMutationTiming, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut remote_read_nanos__ = None;
                let mut token_check_nanos__ = None;
                let mut remote_write_nanos__ = None;
                let mut acknowledgement_nanos__ = None;
                let mut queue_wait_nanos__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::RemoteReadNanos => {
                            if remote_read_nanos__.is_some() {
                                return Err(serde::de::Error::duplicate_field("remoteReadNanos"));
                            }
                            remote_read_nanos__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::TokenCheckNanos => {
                            if token_check_nanos__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tokenCheckNanos"));
                            }
                            token_check_nanos__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::RemoteWriteNanos => {
                            if remote_write_nanos__.is_some() {
                                return Err(serde::de::Error::duplicate_field("remoteWriteNanos"));
                            }
                            remote_write_nanos__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::AcknowledgementNanos => {
                            if acknowledgement_nanos__.is_some() {
                                return Err(serde::de::Error::duplicate_field("acknowledgementNanos"));
                            }
                            acknowledgement_nanos__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::QueueWaitNanos => {
                            if queue_wait_nanos__.is_some() {
                                return Err(serde::de::Error::duplicate_field("queueWaitNanos"));
                            }
                            queue_wait_nanos__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceMutationTiming {
                    remote_read_nanos: remote_read_nanos__.unwrap_or_default(),
                    token_check_nanos: token_check_nanos__.unwrap_or_default(),
                    remote_write_nanos: remote_write_nanos__.unwrap_or_default(),
                    acknowledgement_nanos: acknowledgement_nanos__.unwrap_or_default(),
                    queue_wait_nanos: queue_wait_nanos__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceMutationTiming", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceNotWorkingRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if self.expected_token.is_some() {
            len += 1;
        }
        if self.note_id.is_some() {
            len += 1;
        }
        if self.note_text.is_some() {
            len += 1;
        }
        if !self.evidence.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceNotWorkingRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if let Some(v) = self.expected_token.as_ref() {
            struct_ser.serialize_field("expectedToken", v)?;
        }
        if let Some(v) = self.note_id.as_ref() {
            struct_ser.serialize_field("noteId", v)?;
        }
        if let Some(v) = self.note_text.as_ref() {
            struct_ser.serialize_field("noteText", v)?;
        }
        if !self.evidence.is_empty() {
            struct_ser.serialize_field("evidence", &self.evidence)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceNotWorkingRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
            "expected_token",
            "expectedToken",
            "note_id",
            "noteId",
            "note_text",
            "noteText",
            "evidence",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            ExpectedToken,
            NoteId,
            NoteText,
            Evidence,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            "expectedToken" | "expected_token" => Ok(GeneratedField::ExpectedToken),
                            "noteId" | "note_id" => Ok(GeneratedField::NoteId),
                            "noteText" | "note_text" => Ok(GeneratedField::NoteText),
                            "evidence" => Ok(GeneratedField::Evidence),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceNotWorkingRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceNotWorkingRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceNotWorkingRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                let mut expected_token__ = None;
                let mut note_id__ = None;
                let mut note_text__ = None;
                let mut evidence__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ExpectedToken => {
                            if expected_token__.is_some() {
                                return Err(serde::de::Error::duplicate_field("expectedToken"));
                            }
                            expected_token__ = map_.next_value()?;
                        }
                        GeneratedField::NoteId => {
                            if note_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("noteId"));
                            }
                            note_id__ = map_.next_value()?;
                        }
                        GeneratedField::NoteText => {
                            if note_text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("noteText"));
                            }
                            note_text__ = map_.next_value()?;
                        }
                        GeneratedField::Evidence => {
                            if evidence__.is_some() {
                                return Err(serde::de::Error::duplicate_field("evidence"));
                            }
                            evidence__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceNotWorkingRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                    expected_token: expected_token__,
                    note_id: note_id__,
                    note_text: note_text__,
                    evidence: evidence__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceNotWorkingRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceNote {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.id.is_empty() {
            len += 1;
        }
        if self.hotsheet_note_id.is_some() {
            len += 1;
        }
        if !self.kind.is_empty() {
            len += 1;
        }
        if self.kind_explicit {
            len += 1;
        }
        if !self.created_at.is_empty() {
            len += 1;
        }
        if !self.edited_at.is_empty() {
            len += 1;
        }
        if self.summary.is_some() {
            len += 1;
        }
        if self.confidence.is_some() {
            len += 1;
        }
        if self.feedback_for.is_some() {
            len += 1;
        }
        if self.feedback_request {
            len += 1;
        }
        if self.response_to.is_some() {
            len += 1;
        }
        if self.ai_feedback.is_some() {
            len += 1;
        }
        if self.human_edited {
            len += 1;
        }
        if self.actor.is_some() {
            len += 1;
        }
        if !self.text.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceNote", len)?;
        if !self.id.is_empty() {
            struct_ser.serialize_field("id", &self.id)?;
        }
        if let Some(v) = self.hotsheet_note_id.as_ref() {
            struct_ser.serialize_field("hotsheetNoteId", v)?;
        }
        if !self.kind.is_empty() {
            struct_ser.serialize_field("kind", &self.kind)?;
        }
        if self.kind_explicit {
            struct_ser.serialize_field("kindExplicit", &self.kind_explicit)?;
        }
        if !self.created_at.is_empty() {
            struct_ser.serialize_field("createdAt", &self.created_at)?;
        }
        if !self.edited_at.is_empty() {
            struct_ser.serialize_field("editedAt", &self.edited_at)?;
        }
        if let Some(v) = self.summary.as_ref() {
            struct_ser.serialize_field("summary", v)?;
        }
        if let Some(v) = self.confidence.as_ref() {
            struct_ser.serialize_field("confidence", v)?;
        }
        if let Some(v) = self.feedback_for.as_ref() {
            struct_ser.serialize_field("feedbackFor", v)?;
        }
        if self.feedback_request {
            struct_ser.serialize_field("feedbackRequest", &self.feedback_request)?;
        }
        if let Some(v) = self.response_to.as_ref() {
            struct_ser.serialize_field("responseTo", v)?;
        }
        if let Some(v) = self.ai_feedback.as_ref() {
            struct_ser.serialize_field("aiFeedback", v)?;
        }
        if self.human_edited {
            struct_ser.serialize_field("humanEdited", &self.human_edited)?;
        }
        if let Some(v) = self.actor.as_ref() {
            struct_ser.serialize_field("actor", v)?;
        }
        if !self.text.is_empty() {
            struct_ser.serialize_field("text", &self.text)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceNote {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "id",
            "hotsheet_note_id",
            "hotsheetNoteId",
            "kind",
            "kind_explicit",
            "kindExplicit",
            "created_at",
            "createdAt",
            "edited_at",
            "editedAt",
            "summary",
            "confidence",
            "feedback_for",
            "feedbackFor",
            "feedback_request",
            "feedbackRequest",
            "response_to",
            "responseTo",
            "ai_feedback",
            "aiFeedback",
            "human_edited",
            "humanEdited",
            "actor",
            "text",
        ];

        enum GeneratedField {
            Id,
            HotsheetNoteId,
            Kind,
            KindExplicit,
            CreatedAt,
            EditedAt,
            Summary,
            Confidence,
            FeedbackFor,
            FeedbackRequest,
            ResponseTo,
            AiFeedback,
            HumanEdited,
            Actor,
            Text,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "id" => Ok(GeneratedField::Id),
                            "hotsheetNoteId" | "hotsheet_note_id" => Ok(GeneratedField::HotsheetNoteId),
                            "kind" => Ok(GeneratedField::Kind),
                            "kindExplicit" | "kind_explicit" => Ok(GeneratedField::KindExplicit),
                            "createdAt" | "created_at" => Ok(GeneratedField::CreatedAt),
                            "editedAt" | "edited_at" => Ok(GeneratedField::EditedAt),
                            "summary" => Ok(GeneratedField::Summary),
                            "confidence" => Ok(GeneratedField::Confidence),
                            "feedbackFor" | "feedback_for" => Ok(GeneratedField::FeedbackFor),
                            "feedbackRequest" | "feedback_request" => Ok(GeneratedField::FeedbackRequest),
                            "responseTo" | "response_to" => Ok(GeneratedField::ResponseTo),
                            "aiFeedback" | "ai_feedback" => Ok(GeneratedField::AiFeedback),
                            "humanEdited" | "human_edited" => Ok(GeneratedField::HumanEdited),
                            "actor" => Ok(GeneratedField::Actor),
                            "text" => Ok(GeneratedField::Text),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceNote;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceNote")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceNote, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut id__ = None;
                let mut hotsheet_note_id__ = None;
                let mut kind__ = None;
                let mut kind_explicit__ = None;
                let mut created_at__ = None;
                let mut edited_at__ = None;
                let mut summary__ = None;
                let mut confidence__ = None;
                let mut feedback_for__ = None;
                let mut feedback_request__ = None;
                let mut response_to__ = None;
                let mut ai_feedback__ = None;
                let mut human_edited__ = None;
                let mut actor__ = None;
                let mut text__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Id => {
                            if id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("id"));
                            }
                            id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::HotsheetNoteId => {
                            if hotsheet_note_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("hotsheetNoteId"));
                            }
                            hotsheet_note_id__ = map_.next_value()?;
                        }
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::KindExplicit => {
                            if kind_explicit__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kindExplicit"));
                            }
                            kind_explicit__ = Some(map_.next_value()?);
                        }
                        GeneratedField::CreatedAt => {
                            if created_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdAt"));
                            }
                            created_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::EditedAt => {
                            if edited_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("editedAt"));
                            }
                            edited_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Summary => {
                            if summary__.is_some() {
                                return Err(serde::de::Error::duplicate_field("summary"));
                            }
                            summary__ = map_.next_value()?;
                        }
                        GeneratedField::Confidence => {
                            if confidence__.is_some() {
                                return Err(serde::de::Error::duplicate_field("confidence"));
                            }
                            confidence__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::FeedbackFor => {
                            if feedback_for__.is_some() {
                                return Err(serde::de::Error::duplicate_field("feedbackFor"));
                            }
                            feedback_for__ = map_.next_value()?;
                        }
                        GeneratedField::FeedbackRequest => {
                            if feedback_request__.is_some() {
                                return Err(serde::de::Error::duplicate_field("feedbackRequest"));
                            }
                            feedback_request__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ResponseTo => {
                            if response_to__.is_some() {
                                return Err(serde::de::Error::duplicate_field("responseTo"));
                            }
                            response_to__ = map_.next_value()?;
                        }
                        GeneratedField::AiFeedback => {
                            if ai_feedback__.is_some() {
                                return Err(serde::de::Error::duplicate_field("aiFeedback"));
                            }
                            ai_feedback__ = map_.next_value()?;
                        }
                        GeneratedField::HumanEdited => {
                            if human_edited__.is_some() {
                                return Err(serde::de::Error::duplicate_field("humanEdited"));
                            }
                            human_edited__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Actor => {
                            if actor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("actor"));
                            }
                            actor__ = map_.next_value()?;
                        }
                        GeneratedField::Text => {
                            if text__.is_some() {
                                return Err(serde::de::Error::duplicate_field("text"));
                            }
                            text__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceNote {
                    id: id__.unwrap_or_default(),
                    hotsheet_note_id: hotsheet_note_id__,
                    kind: kind__.unwrap_or_default(),
                    kind_explicit: kind_explicit__.unwrap_or_default(),
                    created_at: created_at__.unwrap_or_default(),
                    edited_at: edited_at__.unwrap_or_default(),
                    summary: summary__,
                    confidence: confidence__,
                    feedback_for: feedback_for__,
                    feedback_request: feedback_request__.unwrap_or_default(),
                    response_to: response_to__,
                    ai_feedback: ai_feedback__,
                    human_edited: human_edited__.unwrap_or_default(),
                    actor: actor__,
                    text: text__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceNote", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceNoteRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.note_id.is_empty() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceNoteRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.note_id.is_empty() {
            struct_ser.serialize_field("noteId", &self.note_id)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceNoteRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "note_id",
            "noteId",
            "now",
        ];

        enum GeneratedField {
            Ticket,
            NoteId,
            Now,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "noteId" | "note_id" => Ok(GeneratedField::NoteId),
                            "now" => Ok(GeneratedField::Now),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceNoteRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceNoteRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceNoteRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut note_id__ = None;
                let mut now__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::NoteId => {
                            if note_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("noteId"));
                            }
                            note_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceNoteRequest {
                    ticket: ticket__,
                    note_id: note_id__.unwrap_or_default(),
                    now: now__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceNoteRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceOrchestrationLink {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.target_id.is_empty() {
            len += 1;
        }
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.native_id.is_some() {
            len += 1;
        }
        if !self.relation.is_empty() {
            len += 1;
        }
        if self.operation_id.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceOrchestrationLink", len)?;
        if !self.target_id.is_empty() {
            struct_ser.serialize_field("targetId", &self.target_id)?;
        }
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.native_id.as_ref() {
            struct_ser.serialize_field("nativeId", v)?;
        }
        if !self.relation.is_empty() {
            struct_ser.serialize_field("relation", &self.relation)?;
        }
        if let Some(v) = self.operation_id.as_ref() {
            struct_ser.serialize_field("operationId", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceOrchestrationLink {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "target_id",
            "targetId",
            "connection_id",
            "connectionId",
            "native_id",
            "nativeId",
            "relation",
            "operation_id",
            "operationId",
        ];

        enum GeneratedField {
            TargetId,
            ConnectionId,
            NativeId,
            Relation,
            OperationId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "targetId" | "target_id" => Ok(GeneratedField::TargetId),
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "nativeId" | "native_id" => Ok(GeneratedField::NativeId),
                            "relation" => Ok(GeneratedField::Relation),
                            "operationId" | "operation_id" => Ok(GeneratedField::OperationId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceOrchestrationLink;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceOrchestrationLink")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceOrchestrationLink, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut target_id__ = None;
                let mut connection_id__ = None;
                let mut native_id__ = None;
                let mut relation__ = None;
                let mut operation_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::TargetId => {
                            if target_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("targetId"));
                            }
                            target_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::NativeId => {
                            if native_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nativeId"));
                            }
                            native_id__ = map_.next_value()?;
                        }
                        GeneratedField::Relation => {
                            if relation__.is_some() {
                                return Err(serde::de::Error::duplicate_field("relation"));
                            }
                            relation__ = Some(map_.next_value()?);
                        }
                        GeneratedField::OperationId => {
                            if operation_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("operationId"));
                            }
                            operation_id__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceOrchestrationLink {
                    target_id: target_id__.unwrap_or_default(),
                    connection_id: connection_id__.unwrap_or_default(),
                    native_id: native_id__,
                    relation: relation__.unwrap_or_default(),
                    operation_id: operation_id__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceOrchestrationLink", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourcePage {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.tickets.is_empty() {
            len += 1;
        }
        if self.next_cursor.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourcePage", len)?;
        if !self.tickets.is_empty() {
            struct_ser.serialize_field("tickets", &self.tickets)?;
        }
        if let Some(v) = self.next_cursor.as_ref() {
            struct_ser.serialize_field("nextCursor", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourcePage {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "tickets",
            "next_cursor",
            "nextCursor",
        ];

        enum GeneratedField {
            Tickets,
            NextCursor,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "tickets" => Ok(GeneratedField::Tickets),
                            "nextCursor" | "next_cursor" => Ok(GeneratedField::NextCursor),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourcePage;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourcePage")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourcePage, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut tickets__ = None;
                let mut next_cursor__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Tickets => {
                            if tickets__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tickets"));
                            }
                            tickets__ = Some(map_.next_value()?);
                        }
                        GeneratedField::NextCursor => {
                            if next_cursor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nextCursor"));
                            }
                            next_cursor__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourcePage {
                    tickets: tickets__.unwrap_or_default(),
                    next_cursor: next_cursor__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourcePage", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceParseNativeIdRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.input.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceParseNativeIdRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.input.is_empty() {
            struct_ser.serialize_field("input", &self.input)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceParseNativeIdRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "input",
        ];

        enum GeneratedField {
            ConnectionId,
            Input,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "input" => Ok(GeneratedField::Input),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceParseNativeIdRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceParseNativeIdRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceParseNativeIdRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut input__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Input => {
                            if input__.is_some() {
                                return Err(serde::de::Error::duplicate_field("input"));
                            }
                            input__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceParseNativeIdRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    input: input__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceParseNativeIdRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourcePoint {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.x != 0 {
            len += 1;
        }
        if self.y != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourcePoint", len)?;
        if self.x != 0 {
            struct_ser.serialize_field("x", &self.x)?;
        }
        if self.y != 0 {
            struct_ser.serialize_field("y", &self.y)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourcePoint {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "x",
            "y",
        ];

        enum GeneratedField {
            X,
            Y,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "x" => Ok(GeneratedField::X),
                            "y" => Ok(GeneratedField::Y),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourcePoint;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourcePoint")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourcePoint, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut x__ = None;
                let mut y__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::X => {
                            if x__.is_some() {
                                return Err(serde::de::Error::duplicate_field("x"));
                            }
                            x__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Y => {
                            if y__.is_some() {
                                return Err(serde::de::Error::duplicate_field("y"));
                            }
                            y__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourcePoint {
                    x: x__.unwrap_or_default(),
                    y: y__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourcePoint", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceProjectRef {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.project_id.is_empty() {
            len += 1;
        }
        if self.ticket.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceProjectRef", len)?;
        if !self.project_id.is_empty() {
            struct_ser.serialize_field("projectId", &self.project_id)?;
        }
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceProjectRef {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "project_id",
            "projectId",
            "ticket",
        ];

        enum GeneratedField {
            ProjectId,
            Ticket,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "projectId" | "project_id" => Ok(GeneratedField::ProjectId),
                            "ticket" => Ok(GeneratedField::Ticket),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceProjectRef;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceProjectRef")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceProjectRef, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut project_id__ = None;
                let mut ticket__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ProjectId => {
                            if project_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("projectId"));
                            }
                            project_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceProjectRef {
                    project_id: project_id__.unwrap_or_default(),
                    ticket: ticket__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceProjectRef", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourcePurgeOutcome {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.outcome.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourcePurgeOutcome", len)?;
        if let Some(v) = self.outcome.as_ref() {
            match v {
                ticket_source_purge_outcome::Outcome::Purged(v) => {
                    struct_ser.serialize_field("purged", v)?;
                }
                ticket_source_purge_outcome::Outcome::RetainedReason(v) => {
                    struct_ser.serialize_field("retainedReason", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourcePurgeOutcome {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "purged",
            "retained_reason",
            "retainedReason",
        ];

        enum GeneratedField {
            Purged,
            RetainedReason,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "purged" => Ok(GeneratedField::Purged),
                            "retainedReason" | "retained_reason" => Ok(GeneratedField::RetainedReason),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourcePurgeOutcome;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourcePurgeOutcome")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourcePurgeOutcome, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut outcome__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Purged => {
                            if outcome__.is_some() {
                                return Err(serde::de::Error::duplicate_field("purged"));
                            }
                            outcome__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_purge_outcome::Outcome::Purged)
;
                        }
                        GeneratedField::RetainedReason => {
                            if outcome__.is_some() {
                                return Err(serde::de::Error::duplicate_field("retainedReason"));
                            }
                            outcome__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_purge_outcome::Outcome::RetainedReason);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourcePurgeOutcome {
                    outcome: outcome__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourcePurgeOutcome", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceQueryAfterRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.filters.is_some() {
            len += 1;
        }
        if self.after.is_some() {
            len += 1;
        }
        if self.resume.is_some() {
            len += 1;
        }
        if self.limit != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceQueryAfterRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.filters.as_ref() {
            struct_ser.serialize_field("filters", v)?;
        }
        if let Some(v) = self.after.as_ref() {
            struct_ser.serialize_field("after", v)?;
        }
        if let Some(v) = self.resume.as_ref() {
            struct_ser.serialize_field("resume", v)?;
        }
        if self.limit != 0 {
            struct_ser.serialize_field("limit", &self.limit)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceQueryAfterRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "filters",
            "after",
            "resume",
            "limit",
        ];

        enum GeneratedField {
            ConnectionId,
            Filters,
            After,
            Resume,
            Limit,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "filters" => Ok(GeneratedField::Filters),
                            "after" => Ok(GeneratedField::After),
                            "resume" => Ok(GeneratedField::Resume),
                            "limit" => Ok(GeneratedField::Limit),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceQueryAfterRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceQueryAfterRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceQueryAfterRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut filters__ = None;
                let mut after__ = None;
                let mut resume__ = None;
                let mut limit__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Filters => {
                            if filters__.is_some() {
                                return Err(serde::de::Error::duplicate_field("filters"));
                            }
                            filters__ = map_.next_value()?;
                        }
                        GeneratedField::After => {
                            if after__.is_some() {
                                return Err(serde::de::Error::duplicate_field("after"));
                            }
                            after__ = map_.next_value()?;
                        }
                        GeneratedField::Resume => {
                            if resume__.is_some() {
                                return Err(serde::de::Error::duplicate_field("resume"));
                            }
                            resume__ = map_.next_value()?;
                        }
                        GeneratedField::Limit => {
                            if limit__.is_some() {
                                return Err(serde::de::Error::duplicate_field("limit"));
                            }
                            limit__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceQueryAfterRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    filters: filters__,
                    after: after__,
                    resume: resume__,
                    limit: limit__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceQueryAfterRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceQueryPageRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.filters.is_some() {
            len += 1;
        }
        if self.cursor.is_some() {
            len += 1;
        }
        if self.limit != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceQueryPageRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.filters.as_ref() {
            struct_ser.serialize_field("filters", v)?;
        }
        if let Some(v) = self.cursor.as_ref() {
            struct_ser.serialize_field("cursor", v)?;
        }
        if self.limit != 0 {
            struct_ser.serialize_field("limit", &self.limit)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceQueryPageRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "filters",
            "cursor",
            "limit",
        ];

        enum GeneratedField {
            ConnectionId,
            Filters,
            Cursor,
            Limit,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "filters" => Ok(GeneratedField::Filters),
                            "cursor" => Ok(GeneratedField::Cursor),
                            "limit" => Ok(GeneratedField::Limit),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceQueryPageRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceQueryPageRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceQueryPageRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut filters__ = None;
                let mut cursor__ = None;
                let mut limit__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Filters => {
                            if filters__.is_some() {
                                return Err(serde::de::Error::duplicate_field("filters"));
                            }
                            filters__ = map_.next_value()?;
                        }
                        GeneratedField::Cursor => {
                            if cursor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cursor"));
                            }
                            cursor__ = map_.next_value()?;
                        }
                        GeneratedField::Limit => {
                            if limit__.is_some() {
                                return Err(serde::de::Error::duplicate_field("limit"));
                            }
                            limit__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceQueryPageRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    filters: filters__,
                    cursor: cursor__,
                    limit: limit__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceQueryPageRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceQueryRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.filters.is_some() {
            len += 1;
        }
        if self.limit.is_some() {
            len += 1;
        }
        if self.page_after.is_some() {
            len += 1;
        }
        if self.after_key.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceQueryRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.filters.as_ref() {
            struct_ser.serialize_field("filters", v)?;
        }
        if let Some(v) = self.limit.as_ref() {
            struct_ser.serialize_field("limit", v)?;
        }
        if let Some(v) = self.page_after.as_ref() {
            struct_ser.serialize_field("pageAfter", v)?;
        }
        if let Some(v) = self.after_key.as_ref() {
            struct_ser.serialize_field("afterKey", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceQueryRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "filters",
            "limit",
            "page_after",
            "pageAfter",
            "after_key",
            "afterKey",
        ];

        enum GeneratedField {
            ConnectionId,
            Filters,
            Limit,
            PageAfter,
            AfterKey,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "filters" => Ok(GeneratedField::Filters),
                            "limit" => Ok(GeneratedField::Limit),
                            "pageAfter" | "page_after" => Ok(GeneratedField::PageAfter),
                            "afterKey" | "after_key" => Ok(GeneratedField::AfterKey),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceQueryRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceQueryRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceQueryRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut filters__ = None;
                let mut limit__ = None;
                let mut page_after__ = None;
                let mut after_key__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Filters => {
                            if filters__.is_some() {
                                return Err(serde::de::Error::duplicate_field("filters"));
                            }
                            filters__ = map_.next_value()?;
                        }
                        GeneratedField::Limit => {
                            if limit__.is_some() {
                                return Err(serde::de::Error::duplicate_field("limit"));
                            }
                            limit__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::PageAfter => {
                            if page_after__.is_some() {
                                return Err(serde::de::Error::duplicate_field("pageAfter"));
                            }
                            page_after__ = map_.next_value()?;
                        }
                        GeneratedField::AfterKey => {
                            if after_key__.is_some() {
                                return Err(serde::de::Error::duplicate_field("afterKey"));
                            }
                            after_key__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceQueryRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    filters: filters__,
                    limit: limit__,
                    page_after: page_after__,
                    after_key: after_key__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceQueryRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceRateAiContentRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if self.feedback.is_some() {
            len += 1;
        }
        if self.actor.is_some() {
            len += 1;
        }
        if self.expected_token.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceRateAiContentRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if let Some(v) = self.feedback.as_ref() {
            struct_ser.serialize_field("feedback", v)?;
        }
        if let Some(v) = self.actor.as_ref() {
            struct_ser.serialize_field("actor", v)?;
        }
        if let Some(v) = self.expected_token.as_ref() {
            struct_ser.serialize_field("expectedToken", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceRateAiContentRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
            "feedback",
            "actor",
            "expected_token",
            "expectedToken",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            Feedback,
            Actor,
            ExpectedToken,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            "feedback" => Ok(GeneratedField::Feedback),
                            "actor" => Ok(GeneratedField::Actor),
                            "expectedToken" | "expected_token" => Ok(GeneratedField::ExpectedToken),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceRateAiContentRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceRateAiContentRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceRateAiContentRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                let mut feedback__ = None;
                let mut actor__ = None;
                let mut expected_token__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Feedback => {
                            if feedback__.is_some() {
                                return Err(serde::de::Error::duplicate_field("feedback"));
                            }
                            feedback__ = map_.next_value()?;
                        }
                        GeneratedField::Actor => {
                            if actor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("actor"));
                            }
                            actor__ = map_.next_value()?;
                        }
                        GeneratedField::ExpectedToken => {
                            if expected_token__.is_some() {
                                return Err(serde::de::Error::duplicate_field("expectedToken"));
                            }
                            expected_token__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceRateAiContentRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                    feedback: feedback__,
                    actor: actor__,
                    expected_token: expected_token__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceRateAiContentRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceRectangle {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.x != 0 {
            len += 1;
        }
        if self.y != 0 {
            len += 1;
        }
        if self.width != 0 {
            len += 1;
        }
        if self.height != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceRectangle", len)?;
        if self.x != 0 {
            struct_ser.serialize_field("x", &self.x)?;
        }
        if self.y != 0 {
            struct_ser.serialize_field("y", &self.y)?;
        }
        if self.width != 0 {
            struct_ser.serialize_field("width", &self.width)?;
        }
        if self.height != 0 {
            struct_ser.serialize_field("height", &self.height)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceRectangle {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "x",
            "y",
            "width",
            "height",
        ];

        enum GeneratedField {
            X,
            Y,
            Width,
            Height,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "x" => Ok(GeneratedField::X),
                            "y" => Ok(GeneratedField::Y),
                            "width" => Ok(GeneratedField::Width),
                            "height" => Ok(GeneratedField::Height),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceRectangle;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceRectangle")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceRectangle, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut x__ = None;
                let mut y__ = None;
                let mut width__ = None;
                let mut height__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::X => {
                            if x__.is_some() {
                                return Err(serde::de::Error::duplicate_field("x"));
                            }
                            x__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Y => {
                            if y__.is_some() {
                                return Err(serde::de::Error::duplicate_field("y"));
                            }
                            y__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Width => {
                            if width__.is_some() {
                                return Err(serde::de::Error::duplicate_field("width"));
                            }
                            width__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Height => {
                            if height__.is_some() {
                                return Err(serde::de::Error::duplicate_field("height"));
                            }
                            height__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceRectangle {
                    x: x__.unwrap_or_default(),
                    y: y__.unwrap_or_default(),
                    width: width__.unwrap_or_default(),
                    height: height__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceRectangle", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceRef {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.native_id.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceRef", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.native_id.is_empty() {
            struct_ser.serialize_field("nativeId", &self.native_id)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceRef {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "native_id",
            "nativeId",
        ];

        enum GeneratedField {
            ConnectionId,
            NativeId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "nativeId" | "native_id" => Ok(GeneratedField::NativeId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceRef;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceRef")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceRef, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut native_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::NativeId => {
                            if native_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nativeId"));
                            }
                            native_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceRef {
                    connection_id: connection_id__.unwrap_or_default(),
                    native_id: native_id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceRef", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceReleaseRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if !self.worker.is_empty() {
            len += 1;
        }
        if self.force {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceReleaseRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if !self.worker.is_empty() {
            struct_ser.serialize_field("worker", &self.worker)?;
        }
        if self.force {
            struct_ser.serialize_field("force", &self.force)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceReleaseRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
            "worker",
            "force",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            Worker,
            Force,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            "worker" => Ok(GeneratedField::Worker),
                            "force" => Ok(GeneratedField::Force),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceReleaseRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceReleaseRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceReleaseRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                let mut worker__ = None;
                let mut force__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Worker => {
                            if worker__.is_some() {
                                return Err(serde::de::Error::duplicate_field("worker"));
                            }
                            worker__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Force => {
                            if force__.is_some() {
                                return Err(serde::de::Error::duplicate_field("force"));
                            }
                            force__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceReleaseRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                    worker: worker__.unwrap_or_default(),
                    force: force__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceReleaseRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceRenewRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if !self.lease_expires.is_empty() {
            len += 1;
        }
        if !self.worker.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceRenewRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if !self.lease_expires.is_empty() {
            struct_ser.serialize_field("leaseExpires", &self.lease_expires)?;
        }
        if !self.worker.is_empty() {
            struct_ser.serialize_field("worker", &self.worker)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceRenewRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
            "lease_expires",
            "leaseExpires",
            "worker",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            LeaseExpires,
            Worker,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            "leaseExpires" | "lease_expires" => Ok(GeneratedField::LeaseExpires),
                            "worker" => Ok(GeneratedField::Worker),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceRenewRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceRenewRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceRenewRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                let mut lease_expires__ = None;
                let mut worker__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::LeaseExpires => {
                            if lease_expires__.is_some() {
                                return Err(serde::de::Error::duplicate_field("leaseExpires"));
                            }
                            lease_expires__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Worker => {
                            if worker__.is_some() {
                                return Err(serde::de::Error::duplicate_field("worker"));
                            }
                            worker__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceRenewRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                    lease_expires: lease_expires__.unwrap_or_default(),
                    worker: worker__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceRenewRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceReview {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.who.is_empty() {
            len += 1;
        }
        if !self.kind.is_empty() {
            len += 1;
        }
        if !self.by.is_empty() {
            len += 1;
        }
        if !self.at.is_empty() {
            len += 1;
        }
        if self.requested_by.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceReview", len)?;
        if !self.who.is_empty() {
            struct_ser.serialize_field("who", &self.who)?;
        }
        if !self.kind.is_empty() {
            struct_ser.serialize_field("kind", &self.kind)?;
        }
        if !self.by.is_empty() {
            struct_ser.serialize_field("by", &self.by)?;
        }
        if !self.at.is_empty() {
            struct_ser.serialize_field("at", &self.at)?;
        }
        if let Some(v) = self.requested_by.as_ref() {
            struct_ser.serialize_field("requestedBy", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceReview {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "who",
            "kind",
            "by",
            "at",
            "requested_by",
            "requestedBy",
        ];

        enum GeneratedField {
            Who,
            Kind,
            By,
            At,
            RequestedBy,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "who" => Ok(GeneratedField::Who),
                            "kind" => Ok(GeneratedField::Kind),
                            "by" => Ok(GeneratedField::By),
                            "at" => Ok(GeneratedField::At),
                            "requestedBy" | "requested_by" => Ok(GeneratedField::RequestedBy),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceReview;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceReview")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceReview, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut who__ = None;
                let mut kind__ = None;
                let mut by__ = None;
                let mut at__ = None;
                let mut requested_by__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Who => {
                            if who__.is_some() {
                                return Err(serde::de::Error::duplicate_field("who"));
                            }
                            who__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Kind => {
                            if kind__.is_some() {
                                return Err(serde::de::Error::duplicate_field("kind"));
                            }
                            kind__ = Some(map_.next_value()?);
                        }
                        GeneratedField::By => {
                            if by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("by"));
                            }
                            by__ = Some(map_.next_value()?);
                        }
                        GeneratedField::At => {
                            if at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("at"));
                            }
                            at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::RequestedBy => {
                            if requested_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("requestedBy"));
                            }
                            requested_by__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceReview {
                    who: who__.unwrap_or_default(),
                    kind: kind__.unwrap_or_default(),
                    by: by__.unwrap_or_default(),
                    at: at__.unwrap_or_default(),
                    requested_by: requested_by__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceReview", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceSetAttachmentMarkupRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.attachment_id.is_empty() {
            len += 1;
        }
        if self.expected_revision.is_some() {
            len += 1;
        }
        if !self.annotations.is_empty() {
            len += 1;
        }
        if self.crop.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceSetAttachmentMarkupRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.attachment_id.is_empty() {
            struct_ser.serialize_field("attachmentId", &self.attachment_id)?;
        }
        if let Some(v) = self.expected_revision.as_ref() {
            struct_ser.serialize_field("expectedRevision", v)?;
        }
        if !self.annotations.is_empty() {
            struct_ser.serialize_field("annotations", &self.annotations)?;
        }
        if let Some(v) = self.crop.as_ref() {
            struct_ser.serialize_field("crop", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceSetAttachmentMarkupRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "attachment_id",
            "attachmentId",
            "expected_revision",
            "expectedRevision",
            "annotations",
            "crop",
        ];

        enum GeneratedField {
            Ticket,
            AttachmentId,
            ExpectedRevision,
            Annotations,
            Crop,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "attachmentId" | "attachment_id" => Ok(GeneratedField::AttachmentId),
                            "expectedRevision" | "expected_revision" => Ok(GeneratedField::ExpectedRevision),
                            "annotations" => Ok(GeneratedField::Annotations),
                            "crop" => Ok(GeneratedField::Crop),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceSetAttachmentMarkupRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceSetAttachmentMarkupRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceSetAttachmentMarkupRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut attachment_id__ = None;
                let mut expected_revision__ = None;
                let mut annotations__ = None;
                let mut crop__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::AttachmentId => {
                            if attachment_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachmentId"));
                            }
                            attachment_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ExpectedRevision => {
                            if expected_revision__.is_some() {
                                return Err(serde::de::Error::duplicate_field("expectedRevision"));
                            }
                            expected_revision__ = map_.next_value()?;
                        }
                        GeneratedField::Annotations => {
                            if annotations__.is_some() {
                                return Err(serde::de::Error::duplicate_field("annotations"));
                            }
                            annotations__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Crop => {
                            if crop__.is_some() {
                                return Err(serde::de::Error::duplicate_field("crop"));
                            }
                            crop__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceSetAttachmentMarkupRequest {
                    ticket: ticket__,
                    attachment_id: attachment_id__.unwrap_or_default(),
                    expected_revision: expected_revision__,
                    annotations: annotations__.unwrap_or_default(),
                    crop: crop__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceSetAttachmentMarkupRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceSetGroupOfMembersRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.directory.is_some() {
            len += 1;
        }
        if !self.from_key.is_empty() {
            len += 1;
        }
        if self.to.is_some() {
            len += 1;
        }
        if !self.message.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceSetGroupOfMembersRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.directory.as_ref() {
            struct_ser.serialize_field("directory", v)?;
        }
        if !self.from_key.is_empty() {
            struct_ser.serialize_field("fromKey", &self.from_key)?;
        }
        if let Some(v) = self.to.as_ref() {
            struct_ser.serialize_field("to", v)?;
        }
        if !self.message.is_empty() {
            struct_ser.serialize_field("message", &self.message)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceSetGroupOfMembersRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "directory",
            "from_key",
            "fromKey",
            "to",
            "message",
        ];

        enum GeneratedField {
            ConnectionId,
            Directory,
            FromKey,
            To,
            Message,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "directory" => Ok(GeneratedField::Directory),
                            "fromKey" | "from_key" => Ok(GeneratedField::FromKey),
                            "to" => Ok(GeneratedField::To),
                            "message" => Ok(GeneratedField::Message),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceSetGroupOfMembersRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceSetGroupOfMembersRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceSetGroupOfMembersRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut directory__ = None;
                let mut from_key__ = None;
                let mut to__ = None;
                let mut message__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Directory => {
                            if directory__.is_some() {
                                return Err(serde::de::Error::duplicate_field("directory"));
                            }
                            directory__ = map_.next_value()?;
                        }
                        GeneratedField::FromKey => {
                            if from_key__.is_some() {
                                return Err(serde::de::Error::duplicate_field("fromKey"));
                            }
                            from_key__ = Some(map_.next_value()?);
                        }
                        GeneratedField::To => {
                            if to__.is_some() {
                                return Err(serde::de::Error::duplicate_field("to"));
                            }
                            to__ = map_.next_value()?;
                        }
                        GeneratedField::Message => {
                            if message__.is_some() {
                                return Err(serde::de::Error::duplicate_field("message"));
                            }
                            message__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceSetGroupOfMembersRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    directory: directory__,
                    from_key: from_key__.unwrap_or_default(),
                    to: to__,
                    message: message__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceSetGroupOfMembersRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceStringChange {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.change.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceStringChange", len)?;
        if let Some(v) = self.change.as_ref() {
            match v {
                ticket_source_string_change::Change::Set(v) => {
                    struct_ser.serialize_field("set", v)?;
                }
                ticket_source_string_change::Change::Clear(v) => {
                    struct_ser.serialize_field("clear", v)?;
                }
            }
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceStringChange {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "set",
            "clear",
        ];

        enum GeneratedField {
            Set,
            Clear,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "set" => Ok(GeneratedField::Set),
                            "clear" => Ok(GeneratedField::Clear),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceStringChange;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceStringChange")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceStringChange, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut change__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Set => {
                            if change__.is_some() {
                                return Err(serde::de::Error::duplicate_field("set"));
                            }
                            change__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_string_change::Change::Set);
                        }
                        GeneratedField::Clear => {
                            if change__.is_some() {
                                return Err(serde::de::Error::duplicate_field("clear"));
                            }
                            change__ = map_.next_value::<::std::option::Option<_>>()?.map(ticket_source_string_change::Change::Clear)
;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceStringChange {
                    change: change__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceStringChange", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceStrings {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.values.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceStrings", len)?;
        if !self.values.is_empty() {
            struct_ser.serialize_field("values", &self.values)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceStrings {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "values",
        ];

        enum GeneratedField {
            Values,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "values" => Ok(GeneratedField::Values),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceStrings;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceStrings")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceStrings, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut values__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Values => {
                            if values__.is_some() {
                                return Err(serde::de::Error::duplicate_field("values"));
                            }
                            values__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceStrings {
                    values: values__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceStrings", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceSummary {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.total != 0 {
            len += 1;
        }
        if self.queued != 0 {
            len += 1;
        }
        if self.backlog != 0 {
            len += 1;
        }
        if self.archive != 0 {
            len += 1;
        }
        if self.trash != 0 {
            len += 1;
        }
        if self.open != 0 {
            len += 1;
        }
        if self.up_next != 0 {
            len += 1;
        }
        if self.active != 0 {
            len += 1;
        }
        if self.started != 0 {
            len += 1;
        }
        if self.verified != 0 {
            len += 1;
        }
        if self.completed_today != 0 {
            len += 1;
        }
        if !self.completion_trend.is_empty() {
            len += 1;
        }
        if self.remote_active != 0 {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceSummary", len)?;
        if self.total != 0 {
            struct_ser.serialize_field("total", ToString::to_string(&self.total).as_str())?;
        }
        if self.queued != 0 {
            struct_ser.serialize_field("queued", ToString::to_string(&self.queued).as_str())?;
        }
        if self.backlog != 0 {
            struct_ser.serialize_field("backlog", ToString::to_string(&self.backlog).as_str())?;
        }
        if self.archive != 0 {
            struct_ser.serialize_field("archive", ToString::to_string(&self.archive).as_str())?;
        }
        if self.trash != 0 {
            struct_ser.serialize_field("trash", ToString::to_string(&self.trash).as_str())?;
        }
        if self.open != 0 {
            struct_ser.serialize_field("open", ToString::to_string(&self.open).as_str())?;
        }
        if self.up_next != 0 {
            struct_ser.serialize_field("upNext", ToString::to_string(&self.up_next).as_str())?;
        }
        if self.active != 0 {
            struct_ser.serialize_field("active", ToString::to_string(&self.active).as_str())?;
        }
        if self.started != 0 {
            struct_ser.serialize_field("started", ToString::to_string(&self.started).as_str())?;
        }
        if self.verified != 0 {
            struct_ser.serialize_field("verified", ToString::to_string(&self.verified).as_str())?;
        }
        if self.completed_today != 0 {
            struct_ser.serialize_field("completedToday", ToString::to_string(&self.completed_today).as_str())?;
        }
        if !self.completion_trend.is_empty() {
            struct_ser.serialize_field("completionTrend", &self.completion_trend.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        }
        if self.remote_active != 0 {
            struct_ser.serialize_field("remoteActive", ToString::to_string(&self.remote_active).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceSummary {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "total",
            "queued",
            "backlog",
            "archive",
            "trash",
            "open",
            "up_next",
            "upNext",
            "active",
            "started",
            "verified",
            "completed_today",
            "completedToday",
            "completion_trend",
            "completionTrend",
            "remote_active",
            "remoteActive",
        ];

        enum GeneratedField {
            Total,
            Queued,
            Backlog,
            Archive,
            Trash,
            Open,
            UpNext,
            Active,
            Started,
            Verified,
            CompletedToday,
            CompletionTrend,
            RemoteActive,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "total" => Ok(GeneratedField::Total),
                            "queued" => Ok(GeneratedField::Queued),
                            "backlog" => Ok(GeneratedField::Backlog),
                            "archive" => Ok(GeneratedField::Archive),
                            "trash" => Ok(GeneratedField::Trash),
                            "open" => Ok(GeneratedField::Open),
                            "upNext" | "up_next" => Ok(GeneratedField::UpNext),
                            "active" => Ok(GeneratedField::Active),
                            "started" => Ok(GeneratedField::Started),
                            "verified" => Ok(GeneratedField::Verified),
                            "completedToday" | "completed_today" => Ok(GeneratedField::CompletedToday),
                            "completionTrend" | "completion_trend" => Ok(GeneratedField::CompletionTrend),
                            "remoteActive" | "remote_active" => Ok(GeneratedField::RemoteActive),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceSummary;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceSummary")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceSummary, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut total__ = None;
                let mut queued__ = None;
                let mut backlog__ = None;
                let mut archive__ = None;
                let mut trash__ = None;
                let mut open__ = None;
                let mut up_next__ = None;
                let mut active__ = None;
                let mut started__ = None;
                let mut verified__ = None;
                let mut completed_today__ = None;
                let mut completion_trend__ = None;
                let mut remote_active__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Total => {
                            if total__.is_some() {
                                return Err(serde::de::Error::duplicate_field("total"));
                            }
                            total__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Queued => {
                            if queued__.is_some() {
                                return Err(serde::de::Error::duplicate_field("queued"));
                            }
                            queued__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Backlog => {
                            if backlog__.is_some() {
                                return Err(serde::de::Error::duplicate_field("backlog"));
                            }
                            backlog__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Archive => {
                            if archive__.is_some() {
                                return Err(serde::de::Error::duplicate_field("archive"));
                            }
                            archive__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Trash => {
                            if trash__.is_some() {
                                return Err(serde::de::Error::duplicate_field("trash"));
                            }
                            trash__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Open => {
                            if open__.is_some() {
                                return Err(serde::de::Error::duplicate_field("open"));
                            }
                            open__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::UpNext => {
                            if up_next__.is_some() {
                                return Err(serde::de::Error::duplicate_field("upNext"));
                            }
                            up_next__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Active => {
                            if active__.is_some() {
                                return Err(serde::de::Error::duplicate_field("active"));
                            }
                            active__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Started => {
                            if started__.is_some() {
                                return Err(serde::de::Error::duplicate_field("started"));
                            }
                            started__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::Verified => {
                            if verified__.is_some() {
                                return Err(serde::de::Error::duplicate_field("verified"));
                            }
                            verified__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CompletedToday => {
                            if completed_today__.is_some() {
                                return Err(serde::de::Error::duplicate_field("completedToday"));
                            }
                            completed_today__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::CompletionTrend => {
                            if completion_trend__.is_some() {
                                return Err(serde::de::Error::duplicate_field("completionTrend"));
                            }
                            completion_trend__ =
                                Some(map_.next_value::<Vec<::pbjson::private::NumberDeserialize<_>>>()?
                                    .into_iter().map(|x| x.0).collect())
                            ;
                        }
                        GeneratedField::RemoteActive => {
                            if remote_active__.is_some() {
                                return Err(serde::de::Error::duplicate_field("remoteActive"));
                            }
                            remote_active__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceSummary {
                    total: total__.unwrap_or_default(),
                    queued: queued__.unwrap_or_default(),
                    backlog: backlog__.unwrap_or_default(),
                    archive: archive__.unwrap_or_default(),
                    trash: trash__.unwrap_or_default(),
                    open: open__.unwrap_or_default(),
                    up_next: up_next__.unwrap_or_default(),
                    active: active__.unwrap_or_default(),
                    started: started__.unwrap_or_default(),
                    verified: verified__.unwrap_or_default(),
                    completed_today: completed_today__.unwrap_or_default(),
                    completion_trend: completion_trend__.unwrap_or_default(),
                    remote_active: remote_active__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceSummary", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceSummaryRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if !self.day_starts.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceSummaryRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if !self.day_starts.is_empty() {
            struct_ser.serialize_field("dayStarts", &self.day_starts)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceSummaryRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "now",
            "day_starts",
            "dayStarts",
        ];

        enum GeneratedField {
            ConnectionId,
            Now,
            DayStarts,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "now" => Ok(GeneratedField::Now),
                            "dayStarts" | "day_starts" => Ok(GeneratedField::DayStarts),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceSummaryRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceSummaryRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceSummaryRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut now__ = None;
                let mut day_starts__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::DayStarts => {
                            if day_starts__.is_some() {
                                return Err(serde::de::Error::duplicate_field("dayStarts"));
                            }
                            day_starts__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceSummaryRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    now: now__.unwrap_or_default(),
                    day_starts: day_starts__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceSummaryRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceTicket {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if self.native_url.is_some() {
            len += 1;
        }
        if self.concurrency_token.is_some() {
            len += 1;
        }
        if !self.slug.is_empty() {
            len += 1;
        }
        if !self.title.is_empty() {
            len += 1;
        }
        if !self.details.is_empty() {
            len += 1;
        }
        if !self.category.is_empty() {
            len += 1;
        }
        if !self.priority.is_empty() {
            len += 1;
        }
        if !self.status.is_empty() {
            len += 1;
        }
        if self.started_phase.is_some() {
            len += 1;
        }
        if self.up_next {
            len += 1;
        }
        if self.feedback_needed {
            len += 1;
        }
        if self.needs_review {
            len += 1;
        }
        if !self.tags.is_empty() {
            len += 1;
        }
        if !self.blocked_by.is_empty() {
            len += 1;
        }
        if self.blocked_reason.is_some() {
            len += 1;
        }
        if self.group.is_some() {
            len += 1;
        }
        if !self.created_at.is_empty() {
            len += 1;
        }
        if self.created_by.is_some() {
            len += 1;
        }
        if !self.updated_at.is_empty() {
            len += 1;
        }
        if self.completed_at.is_some() {
            len += 1;
        }
        if self.verified_at.is_some() {
            len += 1;
        }
        if self.closed_at.is_some() {
            len += 1;
        }
        if self.close_reason.is_some() {
            len += 1;
        }
        if self.duplicate_of.is_some() {
            len += 1;
        }
        if !self.assignees.is_empty() {
            len += 1;
        }
        if !self.reviews.is_empty() {
            len += 1;
        }
        if !self.notes.is_empty() {
            len += 1;
        }
        if !self.attachments.is_empty() {
            len += 1;
        }
        if !self.warnings.is_empty() {
            len += 1;
        }
        if self.latest_confidence.is_some() {
            len += 1;
        }
        if self.claimed_by.is_some() {
            len += 1;
        }
        if self.claim_lease_expires_at.is_some() {
            len += 1;
        }
        if self.claim_eta_at.is_some() {
            len += 1;
        }
        if self.worker_label.is_some() {
            len += 1;
        }
        if self.claim_count != 0 {
            len += 1;
        }
        if !self.claim_history.is_empty() {
            len += 1;
        }
        if self.started_phase_since.is_some() {
            len += 1;
        }
        if self.started_phase_estimate_ms.is_some() {
            len += 1;
        }
        if !self.follow_ups.is_empty() {
            len += 1;
        }
        if !self.orchestration_links.is_empty() {
            len += 1;
        }
        if self.transfer_operation_id.is_some() {
            len += 1;
        }
        if self.transferred_from.is_some() {
            len += 1;
        }
        if self.copied_from.is_some() {
            len += 1;
        }
        if self.claim_started_at.is_some() {
            len += 1;
        }
        if self.legacy_number.is_some() {
            len += 1;
        }
        if self.source_schema.is_some() {
            len += 1;
        }
        if self.milestone.is_some() {
            len += 1;
        }
        if self.due_on.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceTicket", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if let Some(v) = self.native_url.as_ref() {
            struct_ser.serialize_field("nativeUrl", v)?;
        }
        if let Some(v) = self.concurrency_token.as_ref() {
            struct_ser.serialize_field("concurrencyToken", v)?;
        }
        if !self.slug.is_empty() {
            struct_ser.serialize_field("slug", &self.slug)?;
        }
        if !self.title.is_empty() {
            struct_ser.serialize_field("title", &self.title)?;
        }
        if !self.details.is_empty() {
            struct_ser.serialize_field("details", &self.details)?;
        }
        if !self.category.is_empty() {
            struct_ser.serialize_field("category", &self.category)?;
        }
        if !self.priority.is_empty() {
            struct_ser.serialize_field("priority", &self.priority)?;
        }
        if !self.status.is_empty() {
            struct_ser.serialize_field("status", &self.status)?;
        }
        if let Some(v) = self.started_phase.as_ref() {
            struct_ser.serialize_field("startedPhase", v)?;
        }
        if self.up_next {
            struct_ser.serialize_field("upNext", &self.up_next)?;
        }
        if self.feedback_needed {
            struct_ser.serialize_field("feedbackNeeded", &self.feedback_needed)?;
        }
        if self.needs_review {
            struct_ser.serialize_field("needsReview", &self.needs_review)?;
        }
        if !self.tags.is_empty() {
            struct_ser.serialize_field("tags", &self.tags)?;
        }
        if !self.blocked_by.is_empty() {
            struct_ser.serialize_field("blockedBy", &self.blocked_by)?;
        }
        if let Some(v) = self.blocked_reason.as_ref() {
            struct_ser.serialize_field("blockedReason", v)?;
        }
        if let Some(v) = self.group.as_ref() {
            struct_ser.serialize_field("group", v)?;
        }
        if !self.created_at.is_empty() {
            struct_ser.serialize_field("createdAt", &self.created_at)?;
        }
        if let Some(v) = self.created_by.as_ref() {
            struct_ser.serialize_field("createdBy", v)?;
        }
        if !self.updated_at.is_empty() {
            struct_ser.serialize_field("updatedAt", &self.updated_at)?;
        }
        if let Some(v) = self.completed_at.as_ref() {
            struct_ser.serialize_field("completedAt", v)?;
        }
        if let Some(v) = self.verified_at.as_ref() {
            struct_ser.serialize_field("verifiedAt", v)?;
        }
        if let Some(v) = self.closed_at.as_ref() {
            struct_ser.serialize_field("closedAt", v)?;
        }
        if let Some(v) = self.close_reason.as_ref() {
            struct_ser.serialize_field("closeReason", v)?;
        }
        if let Some(v) = self.duplicate_of.as_ref() {
            struct_ser.serialize_field("duplicateOf", v)?;
        }
        if !self.assignees.is_empty() {
            struct_ser.serialize_field("assignees", &self.assignees)?;
        }
        if !self.reviews.is_empty() {
            struct_ser.serialize_field("reviews", &self.reviews)?;
        }
        if !self.notes.is_empty() {
            struct_ser.serialize_field("notes", &self.notes)?;
        }
        if !self.attachments.is_empty() {
            struct_ser.serialize_field("attachments", &self.attachments)?;
        }
        if !self.warnings.is_empty() {
            struct_ser.serialize_field("warnings", &self.warnings)?;
        }
        if let Some(v) = self.latest_confidence.as_ref() {
            struct_ser.serialize_field("latestConfidence", v)?;
        }
        if let Some(v) = self.claimed_by.as_ref() {
            struct_ser.serialize_field("claimedBy", v)?;
        }
        if let Some(v) = self.claim_lease_expires_at.as_ref() {
            struct_ser.serialize_field("claimLeaseExpiresAt", v)?;
        }
        if let Some(v) = self.claim_eta_at.as_ref() {
            struct_ser.serialize_field("claimEtaAt", v)?;
        }
        if let Some(v) = self.worker_label.as_ref() {
            struct_ser.serialize_field("workerLabel", v)?;
        }
        if self.claim_count != 0 {
            struct_ser.serialize_field("claimCount", &self.claim_count)?;
        }
        if !self.claim_history.is_empty() {
            struct_ser.serialize_field("claimHistory", &self.claim_history)?;
        }
        if let Some(v) = self.started_phase_since.as_ref() {
            struct_ser.serialize_field("startedPhaseSince", v)?;
        }
        if let Some(v) = self.started_phase_estimate_ms.as_ref() {
            struct_ser.serialize_field("startedPhaseEstimateMs", ToString::to_string(&v).as_str())?;
        }
        if !self.follow_ups.is_empty() {
            struct_ser.serialize_field("followUps", &self.follow_ups)?;
        }
        if !self.orchestration_links.is_empty() {
            struct_ser.serialize_field("orchestrationLinks", &self.orchestration_links)?;
        }
        if let Some(v) = self.transfer_operation_id.as_ref() {
            struct_ser.serialize_field("transferOperationId", v)?;
        }
        if let Some(v) = self.transferred_from.as_ref() {
            struct_ser.serialize_field("transferredFrom", v)?;
        }
        if let Some(v) = self.copied_from.as_ref() {
            struct_ser.serialize_field("copiedFrom", v)?;
        }
        if let Some(v) = self.claim_started_at.as_ref() {
            struct_ser.serialize_field("claimStartedAt", v)?;
        }
        if let Some(v) = self.legacy_number.as_ref() {
            struct_ser.serialize_field("legacyNumber", v)?;
        }
        if let Some(v) = self.source_schema.as_ref() {
            struct_ser.serialize_field("sourceSchema", v)?;
        }
        if let Some(v) = self.milestone.as_ref() {
            struct_ser.serialize_field("milestone", v)?;
        }
        if let Some(v) = self.due_on.as_ref() {
            struct_ser.serialize_field("dueOn", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceTicket {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "native_url",
            "nativeUrl",
            "concurrency_token",
            "concurrencyToken",
            "slug",
            "title",
            "details",
            "category",
            "priority",
            "status",
            "started_phase",
            "startedPhase",
            "up_next",
            "upNext",
            "feedback_needed",
            "feedbackNeeded",
            "needs_review",
            "needsReview",
            "tags",
            "blocked_by",
            "blockedBy",
            "blocked_reason",
            "blockedReason",
            "group",
            "created_at",
            "createdAt",
            "created_by",
            "createdBy",
            "updated_at",
            "updatedAt",
            "completed_at",
            "completedAt",
            "verified_at",
            "verifiedAt",
            "closed_at",
            "closedAt",
            "close_reason",
            "closeReason",
            "duplicate_of",
            "duplicateOf",
            "assignees",
            "reviews",
            "notes",
            "attachments",
            "warnings",
            "latest_confidence",
            "latestConfidence",
            "claimed_by",
            "claimedBy",
            "claim_lease_expires_at",
            "claimLeaseExpiresAt",
            "claim_eta_at",
            "claimEtaAt",
            "worker_label",
            "workerLabel",
            "claim_count",
            "claimCount",
            "claim_history",
            "claimHistory",
            "started_phase_since",
            "startedPhaseSince",
            "started_phase_estimate_ms",
            "startedPhaseEstimateMs",
            "follow_ups",
            "followUps",
            "orchestration_links",
            "orchestrationLinks",
            "transfer_operation_id",
            "transferOperationId",
            "transferred_from",
            "transferredFrom",
            "copied_from",
            "copiedFrom",
            "claim_started_at",
            "claimStartedAt",
            "legacy_number",
            "legacyNumber",
            "source_schema",
            "sourceSchema",
            "milestone",
            "due_on",
            "dueOn",
        ];

        enum GeneratedField {
            Ticket,
            NativeUrl,
            ConcurrencyToken,
            Slug,
            Title,
            Details,
            Category,
            Priority,
            Status,
            StartedPhase,
            UpNext,
            FeedbackNeeded,
            NeedsReview,
            Tags,
            BlockedBy,
            BlockedReason,
            Group,
            CreatedAt,
            CreatedBy,
            UpdatedAt,
            CompletedAt,
            VerifiedAt,
            ClosedAt,
            CloseReason,
            DuplicateOf,
            Assignees,
            Reviews,
            Notes,
            Attachments,
            Warnings,
            LatestConfidence,
            ClaimedBy,
            ClaimLeaseExpiresAt,
            ClaimEtaAt,
            WorkerLabel,
            ClaimCount,
            ClaimHistory,
            StartedPhaseSince,
            StartedPhaseEstimateMs,
            FollowUps,
            OrchestrationLinks,
            TransferOperationId,
            TransferredFrom,
            CopiedFrom,
            ClaimStartedAt,
            LegacyNumber,
            SourceSchema,
            Milestone,
            DueOn,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "nativeUrl" | "native_url" => Ok(GeneratedField::NativeUrl),
                            "concurrencyToken" | "concurrency_token" => Ok(GeneratedField::ConcurrencyToken),
                            "slug" => Ok(GeneratedField::Slug),
                            "title" => Ok(GeneratedField::Title),
                            "details" => Ok(GeneratedField::Details),
                            "category" => Ok(GeneratedField::Category),
                            "priority" => Ok(GeneratedField::Priority),
                            "status" => Ok(GeneratedField::Status),
                            "startedPhase" | "started_phase" => Ok(GeneratedField::StartedPhase),
                            "upNext" | "up_next" => Ok(GeneratedField::UpNext),
                            "feedbackNeeded" | "feedback_needed" => Ok(GeneratedField::FeedbackNeeded),
                            "needsReview" | "needs_review" => Ok(GeneratedField::NeedsReview),
                            "tags" => Ok(GeneratedField::Tags),
                            "blockedBy" | "blocked_by" => Ok(GeneratedField::BlockedBy),
                            "blockedReason" | "blocked_reason" => Ok(GeneratedField::BlockedReason),
                            "group" => Ok(GeneratedField::Group),
                            "createdAt" | "created_at" => Ok(GeneratedField::CreatedAt),
                            "createdBy" | "created_by" => Ok(GeneratedField::CreatedBy),
                            "updatedAt" | "updated_at" => Ok(GeneratedField::UpdatedAt),
                            "completedAt" | "completed_at" => Ok(GeneratedField::CompletedAt),
                            "verifiedAt" | "verified_at" => Ok(GeneratedField::VerifiedAt),
                            "closedAt" | "closed_at" => Ok(GeneratedField::ClosedAt),
                            "closeReason" | "close_reason" => Ok(GeneratedField::CloseReason),
                            "duplicateOf" | "duplicate_of" => Ok(GeneratedField::DuplicateOf),
                            "assignees" => Ok(GeneratedField::Assignees),
                            "reviews" => Ok(GeneratedField::Reviews),
                            "notes" => Ok(GeneratedField::Notes),
                            "attachments" => Ok(GeneratedField::Attachments),
                            "warnings" => Ok(GeneratedField::Warnings),
                            "latestConfidence" | "latest_confidence" => Ok(GeneratedField::LatestConfidence),
                            "claimedBy" | "claimed_by" => Ok(GeneratedField::ClaimedBy),
                            "claimLeaseExpiresAt" | "claim_lease_expires_at" => Ok(GeneratedField::ClaimLeaseExpiresAt),
                            "claimEtaAt" | "claim_eta_at" => Ok(GeneratedField::ClaimEtaAt),
                            "workerLabel" | "worker_label" => Ok(GeneratedField::WorkerLabel),
                            "claimCount" | "claim_count" => Ok(GeneratedField::ClaimCount),
                            "claimHistory" | "claim_history" => Ok(GeneratedField::ClaimHistory),
                            "startedPhaseSince" | "started_phase_since" => Ok(GeneratedField::StartedPhaseSince),
                            "startedPhaseEstimateMs" | "started_phase_estimate_ms" => Ok(GeneratedField::StartedPhaseEstimateMs),
                            "followUps" | "follow_ups" => Ok(GeneratedField::FollowUps),
                            "orchestrationLinks" | "orchestration_links" => Ok(GeneratedField::OrchestrationLinks),
                            "transferOperationId" | "transfer_operation_id" => Ok(GeneratedField::TransferOperationId),
                            "transferredFrom" | "transferred_from" => Ok(GeneratedField::TransferredFrom),
                            "copiedFrom" | "copied_from" => Ok(GeneratedField::CopiedFrom),
                            "claimStartedAt" | "claim_started_at" => Ok(GeneratedField::ClaimStartedAt),
                            "legacyNumber" | "legacy_number" => Ok(GeneratedField::LegacyNumber),
                            "sourceSchema" | "source_schema" => Ok(GeneratedField::SourceSchema),
                            "milestone" => Ok(GeneratedField::Milestone),
                            "dueOn" | "due_on" => Ok(GeneratedField::DueOn),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceTicket;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceTicket")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceTicket, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut native_url__ = None;
                let mut concurrency_token__ = None;
                let mut slug__ = None;
                let mut title__ = None;
                let mut details__ = None;
                let mut category__ = None;
                let mut priority__ = None;
                let mut status__ = None;
                let mut started_phase__ = None;
                let mut up_next__ = None;
                let mut feedback_needed__ = None;
                let mut needs_review__ = None;
                let mut tags__ = None;
                let mut blocked_by__ = None;
                let mut blocked_reason__ = None;
                let mut group__ = None;
                let mut created_at__ = None;
                let mut created_by__ = None;
                let mut updated_at__ = None;
                let mut completed_at__ = None;
                let mut verified_at__ = None;
                let mut closed_at__ = None;
                let mut close_reason__ = None;
                let mut duplicate_of__ = None;
                let mut assignees__ = None;
                let mut reviews__ = None;
                let mut notes__ = None;
                let mut attachments__ = None;
                let mut warnings__ = None;
                let mut latest_confidence__ = None;
                let mut claimed_by__ = None;
                let mut claim_lease_expires_at__ = None;
                let mut claim_eta_at__ = None;
                let mut worker_label__ = None;
                let mut claim_count__ = None;
                let mut claim_history__ = None;
                let mut started_phase_since__ = None;
                let mut started_phase_estimate_ms__ = None;
                let mut follow_ups__ = None;
                let mut orchestration_links__ = None;
                let mut transfer_operation_id__ = None;
                let mut transferred_from__ = None;
                let mut copied_from__ = None;
                let mut claim_started_at__ = None;
                let mut legacy_number__ = None;
                let mut source_schema__ = None;
                let mut milestone__ = None;
                let mut due_on__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::NativeUrl => {
                            if native_url__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nativeUrl"));
                            }
                            native_url__ = map_.next_value()?;
                        }
                        GeneratedField::ConcurrencyToken => {
                            if concurrency_token__.is_some() {
                                return Err(serde::de::Error::duplicate_field("concurrencyToken"));
                            }
                            concurrency_token__ = map_.next_value()?;
                        }
                        GeneratedField::Slug => {
                            if slug__.is_some() {
                                return Err(serde::de::Error::duplicate_field("slug"));
                            }
                            slug__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Title => {
                            if title__.is_some() {
                                return Err(serde::de::Error::duplicate_field("title"));
                            }
                            title__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Details => {
                            if details__.is_some() {
                                return Err(serde::de::Error::duplicate_field("details"));
                            }
                            details__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Category => {
                            if category__.is_some() {
                                return Err(serde::de::Error::duplicate_field("category"));
                            }
                            category__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Priority => {
                            if priority__.is_some() {
                                return Err(serde::de::Error::duplicate_field("priority"));
                            }
                            priority__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Status => {
                            if status__.is_some() {
                                return Err(serde::de::Error::duplicate_field("status"));
                            }
                            status__ = Some(map_.next_value()?);
                        }
                        GeneratedField::StartedPhase => {
                            if started_phase__.is_some() {
                                return Err(serde::de::Error::duplicate_field("startedPhase"));
                            }
                            started_phase__ = map_.next_value()?;
                        }
                        GeneratedField::UpNext => {
                            if up_next__.is_some() {
                                return Err(serde::de::Error::duplicate_field("upNext"));
                            }
                            up_next__ = Some(map_.next_value()?);
                        }
                        GeneratedField::FeedbackNeeded => {
                            if feedback_needed__.is_some() {
                                return Err(serde::de::Error::duplicate_field("feedbackNeeded"));
                            }
                            feedback_needed__ = Some(map_.next_value()?);
                        }
                        GeneratedField::NeedsReview => {
                            if needs_review__.is_some() {
                                return Err(serde::de::Error::duplicate_field("needsReview"));
                            }
                            needs_review__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Tags => {
                            if tags__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tags"));
                            }
                            tags__ = Some(map_.next_value()?);
                        }
                        GeneratedField::BlockedBy => {
                            if blocked_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("blockedBy"));
                            }
                            blocked_by__ = Some(map_.next_value()?);
                        }
                        GeneratedField::BlockedReason => {
                            if blocked_reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("blockedReason"));
                            }
                            blocked_reason__ = map_.next_value()?;
                        }
                        GeneratedField::Group => {
                            if group__.is_some() {
                                return Err(serde::de::Error::duplicate_field("group"));
                            }
                            group__ = map_.next_value()?;
                        }
                        GeneratedField::CreatedAt => {
                            if created_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdAt"));
                            }
                            created_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::CreatedBy => {
                            if created_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("createdBy"));
                            }
                            created_by__ = map_.next_value()?;
                        }
                        GeneratedField::UpdatedAt => {
                            if updated_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("updatedAt"));
                            }
                            updated_at__ = Some(map_.next_value()?);
                        }
                        GeneratedField::CompletedAt => {
                            if completed_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("completedAt"));
                            }
                            completed_at__ = map_.next_value()?;
                        }
                        GeneratedField::VerifiedAt => {
                            if verified_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("verifiedAt"));
                            }
                            verified_at__ = map_.next_value()?;
                        }
                        GeneratedField::ClosedAt => {
                            if closed_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("closedAt"));
                            }
                            closed_at__ = map_.next_value()?;
                        }
                        GeneratedField::CloseReason => {
                            if close_reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("closeReason"));
                            }
                            close_reason__ = map_.next_value()?;
                        }
                        GeneratedField::DuplicateOf => {
                            if duplicate_of__.is_some() {
                                return Err(serde::de::Error::duplicate_field("duplicateOf"));
                            }
                            duplicate_of__ = map_.next_value()?;
                        }
                        GeneratedField::Assignees => {
                            if assignees__.is_some() {
                                return Err(serde::de::Error::duplicate_field("assignees"));
                            }
                            assignees__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Reviews => {
                            if reviews__.is_some() {
                                return Err(serde::de::Error::duplicate_field("reviews"));
                            }
                            reviews__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Notes => {
                            if notes__.is_some() {
                                return Err(serde::de::Error::duplicate_field("notes"));
                            }
                            notes__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Attachments => {
                            if attachments__.is_some() {
                                return Err(serde::de::Error::duplicate_field("attachments"));
                            }
                            attachments__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Warnings => {
                            if warnings__.is_some() {
                                return Err(serde::de::Error::duplicate_field("warnings"));
                            }
                            warnings__ = Some(map_.next_value()?);
                        }
                        GeneratedField::LatestConfidence => {
                            if latest_confidence__.is_some() {
                                return Err(serde::de::Error::duplicate_field("latestConfidence"));
                            }
                            latest_confidence__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::ClaimedBy => {
                            if claimed_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimedBy"));
                            }
                            claimed_by__ = map_.next_value()?;
                        }
                        GeneratedField::ClaimLeaseExpiresAt => {
                            if claim_lease_expires_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimLeaseExpiresAt"));
                            }
                            claim_lease_expires_at__ = map_.next_value()?;
                        }
                        GeneratedField::ClaimEtaAt => {
                            if claim_eta_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimEtaAt"));
                            }
                            claim_eta_at__ = map_.next_value()?;
                        }
                        GeneratedField::WorkerLabel => {
                            if worker_label__.is_some() {
                                return Err(serde::de::Error::duplicate_field("workerLabel"));
                            }
                            worker_label__ = map_.next_value()?;
                        }
                        GeneratedField::ClaimCount => {
                            if claim_count__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimCount"));
                            }
                            claim_count__ =
                                Some(map_.next_value::<::pbjson::private::NumberDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::ClaimHistory => {
                            if claim_history__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimHistory"));
                            }
                            claim_history__ = Some(map_.next_value()?);
                        }
                        GeneratedField::StartedPhaseSince => {
                            if started_phase_since__.is_some() {
                                return Err(serde::de::Error::duplicate_field("startedPhaseSince"));
                            }
                            started_phase_since__ = map_.next_value()?;
                        }
                        GeneratedField::StartedPhaseEstimateMs => {
                            if started_phase_estimate_ms__.is_some() {
                                return Err(serde::de::Error::duplicate_field("startedPhaseEstimateMs"));
                            }
                            started_phase_estimate_ms__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::FollowUps => {
                            if follow_ups__.is_some() {
                                return Err(serde::de::Error::duplicate_field("followUps"));
                            }
                            follow_ups__ = Some(map_.next_value()?);
                        }
                        GeneratedField::OrchestrationLinks => {
                            if orchestration_links__.is_some() {
                                return Err(serde::de::Error::duplicate_field("orchestrationLinks"));
                            }
                            orchestration_links__ = Some(map_.next_value()?);
                        }
                        GeneratedField::TransferOperationId => {
                            if transfer_operation_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transferOperationId"));
                            }
                            transfer_operation_id__ = map_.next_value()?;
                        }
                        GeneratedField::TransferredFrom => {
                            if transferred_from__.is_some() {
                                return Err(serde::de::Error::duplicate_field("transferredFrom"));
                            }
                            transferred_from__ = map_.next_value()?;
                        }
                        GeneratedField::CopiedFrom => {
                            if copied_from__.is_some() {
                                return Err(serde::de::Error::duplicate_field("copiedFrom"));
                            }
                            copied_from__ = map_.next_value()?;
                        }
                        GeneratedField::ClaimStartedAt => {
                            if claim_started_at__.is_some() {
                                return Err(serde::de::Error::duplicate_field("claimStartedAt"));
                            }
                            claim_started_at__ = map_.next_value()?;
                        }
                        GeneratedField::LegacyNumber => {
                            if legacy_number__.is_some() {
                                return Err(serde::de::Error::duplicate_field("legacyNumber"));
                            }
                            legacy_number__ = map_.next_value()?;
                        }
                        GeneratedField::SourceSchema => {
                            if source_schema__.is_some() {
                                return Err(serde::de::Error::duplicate_field("sourceSchema"));
                            }
                            source_schema__ =
                                map_.next_value::<::std::option::Option<::pbjson::private::NumberDeserialize<_>>>()?.map(|x| x.0)
                            ;
                        }
                        GeneratedField::Milestone => {
                            if milestone__.is_some() {
                                return Err(serde::de::Error::duplicate_field("milestone"));
                            }
                            milestone__ = map_.next_value()?;
                        }
                        GeneratedField::DueOn => {
                            if due_on__.is_some() {
                                return Err(serde::de::Error::duplicate_field("dueOn"));
                            }
                            due_on__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceTicket {
                    ticket: ticket__,
                    native_url: native_url__,
                    concurrency_token: concurrency_token__,
                    slug: slug__.unwrap_or_default(),
                    title: title__.unwrap_or_default(),
                    details: details__.unwrap_or_default(),
                    category: category__.unwrap_or_default(),
                    priority: priority__.unwrap_or_default(),
                    status: status__.unwrap_or_default(),
                    started_phase: started_phase__,
                    up_next: up_next__.unwrap_or_default(),
                    feedback_needed: feedback_needed__.unwrap_or_default(),
                    needs_review: needs_review__.unwrap_or_default(),
                    tags: tags__.unwrap_or_default(),
                    blocked_by: blocked_by__.unwrap_or_default(),
                    blocked_reason: blocked_reason__,
                    group: group__,
                    created_at: created_at__.unwrap_or_default(),
                    created_by: created_by__,
                    updated_at: updated_at__.unwrap_or_default(),
                    completed_at: completed_at__,
                    verified_at: verified_at__,
                    closed_at: closed_at__,
                    close_reason: close_reason__,
                    duplicate_of: duplicate_of__,
                    assignees: assignees__.unwrap_or_default(),
                    reviews: reviews__.unwrap_or_default(),
                    notes: notes__.unwrap_or_default(),
                    attachments: attachments__.unwrap_or_default(),
                    warnings: warnings__.unwrap_or_default(),
                    latest_confidence: latest_confidence__,
                    claimed_by: claimed_by__,
                    claim_lease_expires_at: claim_lease_expires_at__,
                    claim_eta_at: claim_eta_at__,
                    worker_label: worker_label__,
                    claim_count: claim_count__.unwrap_or_default(),
                    claim_history: claim_history__.unwrap_or_default(),
                    started_phase_since: started_phase_since__,
                    started_phase_estimate_ms: started_phase_estimate_ms__,
                    follow_ups: follow_ups__.unwrap_or_default(),
                    orchestration_links: orchestration_links__.unwrap_or_default(),
                    transfer_operation_id: transfer_operation_id__,
                    transferred_from: transferred_from__,
                    copied_from: copied_from__,
                    claim_started_at: claim_started_at__,
                    legacy_number: legacy_number__,
                    source_schema: source_schema__,
                    milestone: milestone__,
                    due_on: due_on__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceTicket", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceTickets {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.tickets.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceTickets", len)?;
        if !self.tickets.is_empty() {
            struct_ser.serialize_field("tickets", &self.tickets)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceTickets {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "tickets",
        ];

        enum GeneratedField {
            Tickets,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "tickets" => Ok(GeneratedField::Tickets),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceTickets;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceTickets")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceTickets, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut tickets__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Tickets => {
                            if tickets__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tickets"));
                            }
                            tickets__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceTickets {
                    tickets: tickets__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceTickets", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceTimedTicketRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceTimedTicketRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceTimedTicketRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceTimedTicketRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceTimedTicketRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceTimedTicketRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceTimedTicketRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceTimedTicketRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceTransfer {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.operation_id.is_empty() {
            len += 1;
        }
        if self.source.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceTransfer", len)?;
        if !self.operation_id.is_empty() {
            struct_ser.serialize_field("operationId", &self.operation_id)?;
        }
        if let Some(v) = self.source.as_ref() {
            struct_ser.serialize_field("source", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceTransfer {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "operation_id",
            "operationId",
            "source",
        ];

        enum GeneratedField {
            OperationId,
            Source,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "operationId" | "operation_id" => Ok(GeneratedField::OperationId),
                            "source" => Ok(GeneratedField::Source),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceTransfer;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceTransfer")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceTransfer, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut operation_id__ = None;
                let mut source__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::OperationId => {
                            if operation_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("operationId"));
                            }
                            operation_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Source => {
                            if source__.is_some() {
                                return Err(serde::de::Error::duplicate_field("source"));
                            }
                            source__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceTransfer {
                    operation_id: operation_id__.unwrap_or_default(),
                    source: source__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceTransfer", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceUpdateRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if !self.now.is_empty() {
            len += 1;
        }
        if self.expected_token.is_some() {
            len += 1;
        }
        if self.title.is_some() {
            len += 1;
        }
        if self.details.is_some() {
            len += 1;
        }
        if self.category.is_some() {
            len += 1;
        }
        if self.priority.is_some() {
            len += 1;
        }
        if self.status.is_some() {
            len += 1;
        }
        if self.started_phase.is_some() {
            len += 1;
        }
        if self.tags.is_some() {
            len += 1;
        }
        if self.up_next.is_some() {
            len += 1;
        }
        if self.blocked_by.is_some() {
            len += 1;
        }
        if self.blocked_reason.is_some() {
            len += 1;
        }
        if self.group.is_some() {
            len += 1;
        }
        if self.actor.is_some() {
            len += 1;
        }
        if self.milestone.is_some() {
            len += 1;
        }
        if self.due_on.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceUpdateRequest", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if !self.now.is_empty() {
            struct_ser.serialize_field("now", &self.now)?;
        }
        if let Some(v) = self.expected_token.as_ref() {
            struct_ser.serialize_field("expectedToken", v)?;
        }
        if let Some(v) = self.title.as_ref() {
            struct_ser.serialize_field("title", v)?;
        }
        if let Some(v) = self.details.as_ref() {
            struct_ser.serialize_field("details", v)?;
        }
        if let Some(v) = self.category.as_ref() {
            struct_ser.serialize_field("category", v)?;
        }
        if let Some(v) = self.priority.as_ref() {
            struct_ser.serialize_field("priority", v)?;
        }
        if let Some(v) = self.status.as_ref() {
            struct_ser.serialize_field("status", v)?;
        }
        if let Some(v) = self.started_phase.as_ref() {
            struct_ser.serialize_field("startedPhase", v)?;
        }
        if let Some(v) = self.tags.as_ref() {
            struct_ser.serialize_field("tags", v)?;
        }
        if let Some(v) = self.up_next.as_ref() {
            struct_ser.serialize_field("upNext", v)?;
        }
        if let Some(v) = self.blocked_by.as_ref() {
            struct_ser.serialize_field("blockedBy", v)?;
        }
        if let Some(v) = self.blocked_reason.as_ref() {
            struct_ser.serialize_field("blockedReason", v)?;
        }
        if let Some(v) = self.group.as_ref() {
            struct_ser.serialize_field("group", v)?;
        }
        if let Some(v) = self.actor.as_ref() {
            struct_ser.serialize_field("actor", v)?;
        }
        if let Some(v) = self.milestone.as_ref() {
            struct_ser.serialize_field("milestone", v)?;
        }
        if let Some(v) = self.due_on.as_ref() {
            struct_ser.serialize_field("dueOn", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceUpdateRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "now",
            "expected_token",
            "expectedToken",
            "title",
            "details",
            "category",
            "priority",
            "status",
            "started_phase",
            "startedPhase",
            "tags",
            "up_next",
            "upNext",
            "blocked_by",
            "blockedBy",
            "blocked_reason",
            "blockedReason",
            "group",
            "actor",
            "milestone",
            "due_on",
            "dueOn",
        ];

        enum GeneratedField {
            Ticket,
            Now,
            ExpectedToken,
            Title,
            Details,
            Category,
            Priority,
            Status,
            StartedPhase,
            Tags,
            UpNext,
            BlockedBy,
            BlockedReason,
            Group,
            Actor,
            Milestone,
            DueOn,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "now" => Ok(GeneratedField::Now),
                            "expectedToken" | "expected_token" => Ok(GeneratedField::ExpectedToken),
                            "title" => Ok(GeneratedField::Title),
                            "details" => Ok(GeneratedField::Details),
                            "category" => Ok(GeneratedField::Category),
                            "priority" => Ok(GeneratedField::Priority),
                            "status" => Ok(GeneratedField::Status),
                            "startedPhase" | "started_phase" => Ok(GeneratedField::StartedPhase),
                            "tags" => Ok(GeneratedField::Tags),
                            "upNext" | "up_next" => Ok(GeneratedField::UpNext),
                            "blockedBy" | "blocked_by" => Ok(GeneratedField::BlockedBy),
                            "blockedReason" | "blocked_reason" => Ok(GeneratedField::BlockedReason),
                            "group" => Ok(GeneratedField::Group),
                            "actor" => Ok(GeneratedField::Actor),
                            "milestone" => Ok(GeneratedField::Milestone),
                            "dueOn" | "due_on" => Ok(GeneratedField::DueOn),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceUpdateRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceUpdateRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceUpdateRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut now__ = None;
                let mut expected_token__ = None;
                let mut title__ = None;
                let mut details__ = None;
                let mut category__ = None;
                let mut priority__ = None;
                let mut status__ = None;
                let mut started_phase__ = None;
                let mut tags__ = None;
                let mut up_next__ = None;
                let mut blocked_by__ = None;
                let mut blocked_reason__ = None;
                let mut group__ = None;
                let mut actor__ = None;
                let mut milestone__ = None;
                let mut due_on__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Now => {
                            if now__.is_some() {
                                return Err(serde::de::Error::duplicate_field("now"));
                            }
                            now__ = Some(map_.next_value()?);
                        }
                        GeneratedField::ExpectedToken => {
                            if expected_token__.is_some() {
                                return Err(serde::de::Error::duplicate_field("expectedToken"));
                            }
                            expected_token__ = map_.next_value()?;
                        }
                        GeneratedField::Title => {
                            if title__.is_some() {
                                return Err(serde::de::Error::duplicate_field("title"));
                            }
                            title__ = map_.next_value()?;
                        }
                        GeneratedField::Details => {
                            if details__.is_some() {
                                return Err(serde::de::Error::duplicate_field("details"));
                            }
                            details__ = map_.next_value()?;
                        }
                        GeneratedField::Category => {
                            if category__.is_some() {
                                return Err(serde::de::Error::duplicate_field("category"));
                            }
                            category__ = map_.next_value()?;
                        }
                        GeneratedField::Priority => {
                            if priority__.is_some() {
                                return Err(serde::de::Error::duplicate_field("priority"));
                            }
                            priority__ = map_.next_value()?;
                        }
                        GeneratedField::Status => {
                            if status__.is_some() {
                                return Err(serde::de::Error::duplicate_field("status"));
                            }
                            status__ = map_.next_value()?;
                        }
                        GeneratedField::StartedPhase => {
                            if started_phase__.is_some() {
                                return Err(serde::de::Error::duplicate_field("startedPhase"));
                            }
                            started_phase__ = map_.next_value()?;
                        }
                        GeneratedField::Tags => {
                            if tags__.is_some() {
                                return Err(serde::de::Error::duplicate_field("tags"));
                            }
                            tags__ = map_.next_value()?;
                        }
                        GeneratedField::UpNext => {
                            if up_next__.is_some() {
                                return Err(serde::de::Error::duplicate_field("upNext"));
                            }
                            up_next__ = map_.next_value()?;
                        }
                        GeneratedField::BlockedBy => {
                            if blocked_by__.is_some() {
                                return Err(serde::de::Error::duplicate_field("blockedBy"));
                            }
                            blocked_by__ = map_.next_value()?;
                        }
                        GeneratedField::BlockedReason => {
                            if blocked_reason__.is_some() {
                                return Err(serde::de::Error::duplicate_field("blockedReason"));
                            }
                            blocked_reason__ = map_.next_value()?;
                        }
                        GeneratedField::Group => {
                            if group__.is_some() {
                                return Err(serde::de::Error::duplicate_field("group"));
                            }
                            group__ = map_.next_value()?;
                        }
                        GeneratedField::Actor => {
                            if actor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("actor"));
                            }
                            actor__ = map_.next_value()?;
                        }
                        GeneratedField::Milestone => {
                            if milestone__.is_some() {
                                return Err(serde::de::Error::duplicate_field("milestone"));
                            }
                            milestone__ = map_.next_value()?;
                        }
                        GeneratedField::DueOn => {
                            if due_on__.is_some() {
                                return Err(serde::de::Error::duplicate_field("dueOn"));
                            }
                            due_on__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceUpdateRequest {
                    ticket: ticket__,
                    now: now__.unwrap_or_default(),
                    expected_token: expected_token__,
                    title: title__,
                    details: details__,
                    category: category__,
                    priority: priority__,
                    status: status__,
                    started_phase: started_phase__,
                    tags: tags__,
                    up_next: up_next__,
                    blocked_by: blocked_by__,
                    blocked_reason: blocked_reason__,
                    group: group__,
                    actor: actor__,
                    milestone: milestone__,
                    due_on: due_on__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceUpdateRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceUpdateResult {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.ticket.is_some() {
            len += 1;
        }
        if self.timing.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceUpdateResult", len)?;
        if let Some(v) = self.ticket.as_ref() {
            struct_ser.serialize_field("ticket", v)?;
        }
        if let Some(v) = self.timing.as_ref() {
            struct_ser.serialize_field("timing", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceUpdateResult {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "ticket",
            "timing",
        ];

        enum GeneratedField {
            Ticket,
            Timing,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "ticket" => Ok(GeneratedField::Ticket),
                            "timing" => Ok(GeneratedField::Timing),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceUpdateResult;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceUpdateResult")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceUpdateResult, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut ticket__ = None;
                let mut timing__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Ticket => {
                            if ticket__.is_some() {
                                return Err(serde::de::Error::duplicate_field("ticket"));
                            }
                            ticket__ = map_.next_value()?;
                        }
                        GeneratedField::Timing => {
                            if timing__.is_some() {
                                return Err(serde::de::Error::duplicate_field("timing"));
                            }
                            timing__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceUpdateResult {
                    ticket: ticket__,
                    timing: timing__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceUpdateResult", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceUploadChunkRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if self.upload.is_some() {
            len += 1;
        }
        if self.chunk.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceUploadChunkRequest", len)?;
        if let Some(v) = self.upload.as_ref() {
            struct_ser.serialize_field("upload", v)?;
        }
        if let Some(v) = self.chunk.as_ref() {
            struct_ser.serialize_field("chunk", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceUploadChunkRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "upload",
            "chunk",
        ];

        enum GeneratedField {
            Upload,
            Chunk,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "upload" => Ok(GeneratedField::Upload),
                            "chunk" => Ok(GeneratedField::Chunk),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceUploadChunkRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceUploadChunkRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceUploadChunkRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut upload__ = None;
                let mut chunk__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::Upload => {
                            if upload__.is_some() {
                                return Err(serde::de::Error::duplicate_field("upload"));
                            }
                            upload__ = map_.next_value()?;
                        }
                        GeneratedField::Chunk => {
                            if chunk__.is_some() {
                                return Err(serde::de::Error::duplicate_field("chunk"));
                            }
                            chunk__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceUploadChunkRequest {
                    upload: upload__,
                    chunk: chunk__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceUploadChunkRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceUploadRef {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.upload_id.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceUploadRef", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.upload_id.is_empty() {
            struct_ser.serialize_field("uploadId", &self.upload_id)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceUploadRef {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "upload_id",
            "uploadId",
        ];

        enum GeneratedField {
            ConnectionId,
            UploadId,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "uploadId" | "upload_id" => Ok(GeneratedField::UploadId),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceUploadRef;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceUploadRef")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceUploadRef, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut upload_id__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::UploadId => {
                            if upload_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("uploadId"));
                            }
                            upload_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceUploadRef {
                    connection_id: connection_id__.unwrap_or_default(),
                    upload_id: upload_id__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceUploadRef", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceWatchRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if self.cursor.is_some() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceWatchRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if let Some(v) = self.cursor.as_ref() {
            struct_ser.serialize_field("cursor", v)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceWatchRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "cursor",
        ];

        enum GeneratedField {
            ConnectionId,
            Cursor,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "cursor" => Ok(GeneratedField::Cursor),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceWatchRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceWatchRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceWatchRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut cursor__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Cursor => {
                            if cursor__.is_some() {
                                return Err(serde::de::Error::duplicate_field("cursor"));
                            }
                            cursor__ = map_.next_value()?;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceWatchRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    cursor: cursor__,
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceWatchRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceWebhookRequest {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.connection_id.is_empty() {
            len += 1;
        }
        if !self.headers.is_empty() {
            len += 1;
        }
        if !self.body.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceWebhookRequest", len)?;
        if !self.connection_id.is_empty() {
            struct_ser.serialize_field("connectionId", &self.connection_id)?;
        }
        if !self.headers.is_empty() {
            struct_ser.serialize_field("headers", &self.headers)?;
        }
        if !self.body.is_empty() {
            struct_ser.serialize_field("body", pbjson::private::base64::Engine::encode(&pbjson::private::base64::engine::general_purpose::STANDARD, &self.body).as_str())?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceWebhookRequest {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "connection_id",
            "connectionId",
            "headers",
            "body",
        ];

        enum GeneratedField {
            ConnectionId,
            Headers,
            Body,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "connectionId" | "connection_id" => Ok(GeneratedField::ConnectionId),
                            "headers" => Ok(GeneratedField::Headers),
                            "body" => Ok(GeneratedField::Body),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceWebhookRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceWebhookRequest")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceWebhookRequest, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut connection_id__ = None;
                let mut headers__ = None;
                let mut body__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::ConnectionId => {
                            if connection_id__.is_some() {
                                return Err(serde::de::Error::duplicate_field("connectionId"));
                            }
                            connection_id__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Headers => {
                            if headers__.is_some() {
                                return Err(serde::de::Error::duplicate_field("headers"));
                            }
                            headers__ = Some(map_.next_value()?);
                        }
                        GeneratedField::Body => {
                            if body__.is_some() {
                                return Err(serde::de::Error::duplicate_field("body"));
                            }
                            body__ =
                                Some(map_.next_value::<::pbjson::private::BytesDeserialize<_>>()?.0)
                            ;
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceWebhookRequest {
                    connection_id: connection_id__.unwrap_or_default(),
                    headers: headers__.unwrap_or_default(),
                    body: body__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceWebhookRequest", FIELDS, GeneratedVisitor)
    }
}
impl serde::Serialize for TicketSourceWebhookResponse {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut len = 0;
        if !self.native_ids.is_empty() {
            len += 1;
        }
        let mut struct_ser = serializer.serialize_struct("hotsheet.plugin.v1.TicketSourceWebhookResponse", len)?;
        if !self.native_ids.is_empty() {
            struct_ser.serialize_field("nativeIds", &self.native_ids)?;
        }
        struct_ser.end()
    }
}
impl<'de> serde::Deserialize<'de> for TicketSourceWebhookResponse {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        const FIELDS: &[&str] = &[
            "native_ids",
            "nativeIds",
        ];

        enum GeneratedField {
            NativeIds,
            __SkipField__,
        }
        impl<'de> serde::Deserialize<'de> for GeneratedField {
            fn deserialize<D>(deserializer: D) -> std::result::Result<GeneratedField, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct GeneratedVisitor;

                impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
                    type Value = GeneratedField;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(formatter, "expected one of: {:?}", &FIELDS)
                    }

                    fn visit_str<E>(self, value: &str) -> std::result::Result<GeneratedField, E>
                    where
                        E: serde::de::Error,
                    {
                        match value {
                            "nativeIds" | "native_ids" => Ok(GeneratedField::NativeIds),
                            _ => Ok(GeneratedField::__SkipField__),
                        }
                    }
                }
                deserializer.deserialize_identifier(GeneratedVisitor)
            }
        }
        struct GeneratedVisitor;
        impl<'de> serde::de::Visitor<'de> for GeneratedVisitor {
            type Value = TicketSourceWebhookResponse;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("struct hotsheet.plugin.v1.TicketSourceWebhookResponse")
            }

            fn visit_map<V>(self, mut map_: V) -> std::result::Result<TicketSourceWebhookResponse, V::Error>
                where
                    V: serde::de::MapAccess<'de>,
            {
                let mut native_ids__ = None;
                while let Some(k) = map_.next_key()? {
                    match k {
                        GeneratedField::NativeIds => {
                            if native_ids__.is_some() {
                                return Err(serde::de::Error::duplicate_field("nativeIds"));
                            }
                            native_ids__ = Some(map_.next_value()?);
                        }
                        GeneratedField::__SkipField__ => {
                            let _ = map_.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(TicketSourceWebhookResponse {
                    native_ids: native_ids__.unwrap_or_default(),
                })
            }
        }
        deserializer.deserialize_struct("hotsheet.plugin.v1.TicketSourceWebhookResponse", FIELDS, GeneratedVisitor)
    }
}

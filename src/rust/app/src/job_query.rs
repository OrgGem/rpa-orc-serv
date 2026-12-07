use crate::{access::ApiError, odata::Options};
use orchestrator_core::{JobQuery, JobSort};
use uuid::Uuid;

pub fn parse(raw: Option<&str>) -> Result<(Options, JobQuery), ApiError> {
    let mut standard = url::form_urlencoded::Serializer::new(String::new());
    let mut query = JobQuery::default();
    let mut filter = None;
    let mut order = None;
    for (key, value) in url::form_urlencoded::parse(raw.unwrap_or("").as_bytes()) {
        match key.as_ref() {
            "$filter" if filter.is_none() => filter = Some(value),
            "$orderby" if order.is_none() => order = Some(value),
            "$filter" | "$orderby" => return Err(ApiError::bad("Duplicate OData option.")),
            _ => {
                standard.append_pair(&key, &value);
            }
        }
    }
    if let Some(order) = order {
        let mut words = order.split_whitespace();
        query.sort = match words.next() {
            Some("Id") => JobSort::Id,
            Some("CreationTime") => JobSort::CreationTime,
            Some("StartTime") => JobSort::StartTime,
            Some("EndTime") => JobSort::EndTime,
            _ => return Err(ApiError::unsupported()),
        };
        query.descending = match words.next() {
            None | Some("asc") => false,
            Some("desc") => true,
            _ => return Err(ApiError::bad("Invalid sort direction.")),
        };
        if words.next().is_some() {
            return Err(ApiError::unsupported());
        }
    }
    if let Some(filter) = filter {
        let (field, rest) = filter
            .trim()
            .split_once(char::is_whitespace)
            .ok_or_else(ApiError::unsupported)?;
        let (operator, value) = rest
            .trim_start()
            .split_once(char::is_whitespace)
            .ok_or_else(ApiError::unsupported)?;
        if operator != "eq" {
            return Err(ApiError::unsupported());
        }
        let v = value.trim();
        match field {
            "Id" => query.id = Some(v.parse().map_err(|_| ApiError::bad("Invalid job id."))?),
            "Key" => {
                let value = if v.starts_with('\'') {
                    crate::odata::string_literal(v)?
                } else {
                    v.to_owned()
                };
                query.key =
                    Some(Uuid::parse_str(&value).map_err(|_| ApiError::bad("Invalid job key."))?);
            }
            "ReleaseName" => query.release_name = Some(crate::odata::string_literal(v)?),
            "State" => {
                let v = v
                    .strip_prefix("UiPath.Server.Configuration.OData.JobState")
                    .unwrap_or(v);
                query.state = Some(
                    serde_json::from_value(crate::odata::string_literal(v)?.into())
                        .map_err(|_| ApiError::bad("Unknown job state."))?,
                );
            }
            _ => return Err(ApiError::unsupported()),
        }
    }
    Ok((Options::parse(Some(&standard.finish()), false)?, query))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_literals_and_sort_are_bound_to_known_fields() {
        let (page,q)=parse(Some("$filter=ReleaseName+eq+%27Team%27%27s+A%26B%27&$orderby=CreationTime+desc&$select=Key&$count=true")).ok().unwrap();
        assert_eq!(q.release_name.as_deref(), Some("Team's A&B"));
        assert!(matches!(q.sort, JobSort::CreationTime) && q.descending && page.count);
        assert_eq!(page.select, ["Key"]);
        assert!(parse(Some("$filter=State+eq+%27Pending%27+or+Id+eq+1")).is_err());
        assert!(parse(Some("$filter=Id+eq+1&$filter=Id+eq+2")).is_err());
        assert!(parse(Some("$orderby=Missing")).is_err());
    }
}

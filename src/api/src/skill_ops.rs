use std::path::Path;

use serde_json::{Value, json};

use crate::folder_skills::{MAX_SKILL_MD_BYTES, SkillHost};
use crate::host::ApiHost;
use crate::registry::{ApiError, ApiResult, Caller, err, errors, fail_with};

fn skill_host<'a>(host: &ApiHost<'a>, caller: &Caller) -> Result<&'a dyn SkillHost, Box<ApiError>> {
    if !caller.skills {
        return Err(err(
            errors::NOT_GRANTED,
            "This caller may not read the user's skills.",
        ));
    }
    host.skills
        .ok_or_else(|| err(errors::UNAVAILABLE, "Skills are not available."))
}

pub(crate) fn op_skills_list(host: &ApiHost<'_>, caller: &Caller) -> ApiResult {
    let skills: Vec<Value> = skill_host(host, caller)?
        .skills(Path::new(&caller.project))
        .into_iter()
        .map(|skill| {
            json!({
                "skill": skill.name,
                "origin": skill.origin.as_str(),
                "files": skill.files,
            })
        })
        .collect();
    Ok(json!({ "skills": skills }))
}

pub(crate) fn op_skills_read(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let skills = skill_host(host, caller)?;
    let skill = params["skill"].as_str().unwrap_or_default();
    let file = params["file"].as_str().unwrap_or_default();
    let Some(bytes) = skills.read(
        Path::new(&caller.project),
        skill,
        file,
        MAX_SKILL_MD_BYTES + 1,
    ) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("The skill \"{skill}\" has no file \"{file}\"; see skills.list."),
            json!({ "skill": skill, "file": file }),
        );
    };
    if bytes.len() > MAX_SKILL_MD_BYTES {
        return fail_with(
            errors::REFUSED,
            format!("\"{file}\" is larger than 256 KiB."),
            json!({ "reason": "too_large" }),
        );
    }
    let size = bytes.len();
    let Ok(data) = String::from_utf8(bytes) else {
        return fail_with(
            errors::REFUSED,
            format!("\"{file}\" is not UTF-8 text."),
            json!({ "reason": "not_text" }),
        );
    };
    Ok(json!({ "skill": skill, "file": file, "size": size, "data": data }))
}

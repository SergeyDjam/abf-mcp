//! Детерминированные пути ABF API.
//!
//! Это не настройки: пути фиксированы протоколом ABF и задаются в коде.
//! Пользовательские настройки (адреса, секреты, платформы) живут в конфиге
//! `rabf`, а настройки самого MCP-сервера — в его TOML.

/// Найти шаблон пути по имени и подставить параметры.
///
/// Возвращает `None`, если имя неизвестно — это ошибка программиста, а не
/// пользователя.
pub fn path(name: &str, params: &[(&str, &str)]) -> Option<String> {
    let template = match name {
        "search" => "/api/v1/search.json",
        "list" => "/api/v1/{type}.json",
        "project_by_id" => "/api/v1/projects/{id}.json",
        "project_get_id" => "/api/v1/projects/get_id.json",
        "project_refs" => "/api/v1/projects/{id}/refs_list.json",
        "project_create" => "/api/v1/projects.json",
        "project_update" => "/api/v1/projects/{id}.json",
        "project_destroy" => "/api/v1/projects/{id}.json",
        "project_fork" => "/api/v1/projects/{id}/fork.json",
        "project_alias" => "/api/v1/projects/{id}/alias.json",
        "project_build_lists" => "/api/v1/projects/{id}/build_lists.json",
        "pull_request" => "/api/v1/projects/{id}/pull_requests.json",
        "repo_add_project" => "/api/v1/repositories/{id}/add_project.json",
        "repo_remove_project" => "/api/v1/repositories/{id}/remove_project.json",
        "repository_by_id" => "/api/v1/repositories/{id}.json",
        // Основной вариант (plain endpoint, встречается в некоторых ABF): без `.json`.
        "repository_projects" => "/api/v1/repositories/{id}/projects",
        // Старый вариант из abf-console-client; используется как fallback.
        "repository_projects_json" => "/api/v1/repositories/{id}/projects.json",
        "group_projects" => "/api/v1/groups/{id}/projects.json",
        "platforms_for_build" => "/api/v1/platforms/platforms_for_build.json",
        "build_list_by_id" => "/api/v1/build_lists/{id}.json",
        "build_lists" => "/api/v1/build_lists.json",
        "publish" => "/api/v1/build_lists/{id}/publish.json",
        "arches" => "/api/v1/arches.json",
        "platforms" => "/api/v1/platforms.json",
        "platform_by_id" => "/api/v1/platforms/{id}.json",
        "user_by_id" => "/api/v1/users/{user}.json",
        "user_by_login" => "/api/v1/users/{user}.json",
        "user_current" => "/api/v1/user.json",
        "group_list" => "/api/v1/groups.json",
        "group_by_id" => "/api/v1/groups/{id}.json",
        "group_members" => "/api/v1/groups/{id}/members.json",
        "project_members" => "/api/v1/projects/{id}/members.json",
        "platform_members" => "/api/v1/platforms/{id}/members.json",
        "pull_requests" => "/api/v1/pull_requests.json",
        "user_pull_requests" => "/api/v1/user/pull_requests.json",
        "project_pull_requests" => "/api/v1/projects/{id}/pull_requests.json",
        "build_cancel" => "/api/v1/build_lists/{id}/cancel.json",
        "build_publish_testing" => "/api/v1/build_lists/{id}/publish_into_testing.json",
        "build_rerun_tests" => "/api/v1/build_lists/{id}/rerun_tests.json",
        "build_reject_publish" => "/api/v1/build_lists/{id}/reject_publish.json",
        "build_create_container" => "/api/v1/build_lists/{id}/create_container.json",
        "file_store_info" => "/api/v1/file_stores.json",
        "file_store_fetch" => "/api/v1/file_stores/{sha1}",
        "file_store_upload" => "/api/v1/upload",
        _ => return None,
    };
    let mut path = template.to_string();
    for (key, value) in params {
        path = path.replace(&format!("{{{}}}", key), value);
    }
    Some(path)
}

/// Endpoint для действия над build list.
pub fn build_action_endpoint(action: &str) -> Option<&'static str> {
    match action {
        "cancel" => Some("build_cancel"),
        "publish_testing" => Some("build_publish_testing"),
        "rerun_tests" => Some("build_rerun_tests"),
        "reject_publish" => Some("build_reject_publish"),
        "create_container" => Some("build_create_container"),
        _ => None,
    }
}

/// Endpoint списка участников проекта/группы/платформы.
pub fn members_endpoint(kind: &str) -> Option<&'static str> {
    match kind {
        "project" => Some("project_members"),
        "group" => Some("group_members"),
        "platform" => Some("platform_members"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_parameters() {
        assert_eq!(
            path("build_list_by_id", &[("id", "42")]).unwrap(),
            "/api/v1/build_lists/42.json"
        );
        assert_eq!(
            path("file_store_fetch", &[("sha1", "abc")]).unwrap(),
            "/api/v1/file_stores/abc"
        );
        assert_eq!(
            path("list", &[("type", "platforms")]).unwrap(),
            "/api/v1/platforms.json"
        );
        assert_eq!(
            path("repository_projects", &[("id", "32")]).unwrap(),
            "/api/v1/repositories/32/projects"
        );
        assert_eq!(
            path("repository_projects_json", &[("id", "32")]).unwrap(),
            "/api/v1/repositories/32/projects.json"
        );
    }

    #[test]
    fn unknown_name_is_rejected() {
        assert!(path("does-not-exist", &[]).is_none());
    }

    #[test]
    fn build_actions_are_mapped() {
        assert_eq!(build_action_endpoint("cancel"), Some("build_cancel"));
        assert_eq!(
            build_action_endpoint("publish_testing"),
            Some("build_publish_testing")
        );
        assert_eq!(build_action_endpoint("unknown"), None);
    }

    #[test]
    fn members_kinds_are_mapped() {
        assert_eq!(members_endpoint("project"), Some("project_members"));
        assert_eq!(members_endpoint("group"), Some("group_members"));
        assert_eq!(members_endpoint("platform"), Some("platform_members"));
        assert_eq!(members_endpoint("repo"), None);
    }
}

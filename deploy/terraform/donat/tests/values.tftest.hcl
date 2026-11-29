# Contains adapted third-party material; see THIRD_PARTY_NOTICES.md.
#
# Plan-only, against a mocked provider: no cluster, no credentials, no API
# call. What is checked is what the module hands the chart.
mock_provider "helm" {}

variables {
  metadata_dir = "../../metadata"
}

run "a_metadata_directory_becomes_files_without_its_tests" {
  command = plan

  assert {
    condition     = contains(keys(local.metadata_files), "databases/databases.yaml")
    error_message = "Nested metadata files must keep their relative path."
  }

  assert {
    condition     = length([for path in keys(local.metadata_files) : path if endswith(path, "_test.yaml")]) == 0
    error_message = "*_test.yaml files are run by `donat test`, not served, and must not be rendered."
  }

  assert {
    condition     = local.values.metadata.source == "configMap"
    error_message = "A metadata directory must select the chart's configMap source."
  }
}

run "the_service_follows_the_charts_name_rule" {
  command = plan

  variables {
    release_name = "shop"
    namespace    = "apps"
  }

  assert {
    condition     = output.service_url == "http://shop-donat.apps.svc.cluster.local:8080"
    error_message = "The Service is named <release>-donat unless the release name already contains donat."
  }
}

run "the_public_url_follows_the_ingress_host_and_its_tls" {
  command = plan

  variables {
    login_enabled           = true
    ingress_host            = "donat.example.com"
    ingress_tls_secret_name = "donat-tls"
  }

  assert {
    condition     = output.public_url == "https://donat.example.com"
    error_message = "A host with a TLS Secret is served over https."
  }
}

run "a_credential_is_not_a_plain_setting" {
  command = plan

  variables {
    env = { DONAT_AUTH_SESSION_KEY = "not-here" }
  }

  expect_failures = [var.env]
}

run "settings_that_only_mention_a_credential_word_are_settings" {
  command = plan

  variables {
    env = {
      DONAT_AUTH_PASSWORD                    = "true"
      DONAT_AUTH_PASSWORD_MIN_LENGTH         = "12"
      DONAT_SSO_GENERIC_TOKEN_ENDPOINT       = "https://idp.example.com/token"
      DONAT_GRAPHQL_MAX_ACTIVE_SUBSCRIPTIONS = "100"
    }
  }

  assert {
    condition     = local.values.env.DONAT_AUTH_PASSWORD == "true"
    error_message = "DONAT_AUTH_PASSWORD is a switch, not a password, and must pass through."
  }
}

run "a_host_without_tls_gives_no_public_url" {
  command = plan

  variables {
    ingress_host = "donat.example.com"
  }

  assert {
    condition     = output.public_url == null
    error_message = "Without TLS on the Ingress the scheme is unknown; guessing http would drop the cookies' Secure flag."
  }
}

run "login_behind_a_host_without_tls_needs_an_explicit_url" {
  command = plan

  variables {
    login_enabled = true
    ingress_host  = "donat.example.com"
  }

  expect_failures = [helm_release.this]
}

run "metadata_that_extends_another_directory_is_refused" {
  command = plan

  variables {
    metadata_dir = "../../../examples/pethub/metadata"
  }

  expect_failures = [helm_release.this]
}

run "metadata_has_one_source" {
  command = plan

  variables {
    metadata_image_path = "/srv/app/metadata"
  }

  expect_failures = [helm_release.this]
}

run "login_needs_an_origin" {
  command = plan

  variables {
    login_enabled = true
  }

  expect_failures = [helm_release.this]
}

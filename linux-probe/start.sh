#!/bin/sh
set -eu
case "${1:-}" in
  suite) exec /usr/local/bin/uipath-suite ;;
  orchestrator) app=UiPath.Orchestrator ;;
  identity) app=UiPath.IdentityServer.Web ;;
  webhooks) app=WebhookService.Api ;;
  catalog) app=UiPath.ResourceCatalogService.Web.Api ;;
  *) echo 'Select orchestrator, identity, webhooks or catalog' >&2; exit 2 ;;
esac
cd "/opt/uipath/apps/$1"
exec dotnet "./$app.dll"

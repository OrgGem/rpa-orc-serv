"""Extract the public JSON CSDL for the ported routes from a 23.4 /odata/$metadata capture."""

import argparse
import json
from pathlib import Path


NS = "UiPath.Server.Configuration.OData"
ENTITIES = (
    "Releases",
    "QueueDefinitions",
    "Sessions",
    "Machines",
    "Assets",
    "Libraries",
    "Processes",
    "RobotLogs",
    "QueueItems",
    "Queues",
    "Jobs",
    "Folders",
    "Users",
    "Roles",
    "Permissions",
    "Tenants",
    "Settings",
    "CredentialStores",
    "Calendars",
    "ProcessSchedules",
)
FIELDS = {
    "Jobs": """Id Key StartTime EndTime State JobPriority SpecificPriorityValue SourceType BatchExecutionKey
               Info CreationTime StartingScheduleId ReleaseName Type InputArguments OutputArguments HostMachineName
               PersistenceId ResumeVersion StopStrategy RuntimeType RequiresUserInteraction ReleaseVersionId
               EntryPointPath OrganizationUnitId OrganizationUnitFullyQualifiedName Reference ProcessType
               ProfilingOptions ResumeOnSameContext LocalSystemAccount MaxExpectedRunningTimeSeconds""",
    "Releases": """Id Key Name Description ProcessKey ProcessVersion EnvironmentId EnvironmentName EntryPointId
                   ProcessType SupportsMultipleEntryPoints RequiresUserInteraction IsAttended AutomationHubIdeaUrl
                   AutoUpdate FeedId InputArguments JobPriority SpecificPriorityValue OrganizationUnitId
                   OrganizationUnitFullyQualifiedName TargetFramework RobotSize RemoteControlAccess
                   LastModificationTime LastModifierUserId CreationTime CreatorUserId""",
    "Machines": """Id Key LicenseKey Name Description Type Scope NonProductionSlots UnattendedSlots
                   HeadlessSlots TestAutomationSlots AutomationCloudSlots AutomationCloudTestAutomationSlots
                   EndpointDetectionStatus RobotVersions AutomationType TargetFramework""",
    "Sessions": """Id HostMachineName MachineId MachineName State ReportingTime Info IsUnresponsive
                   LicenseErrorCode OrganizationUnitId FolderName RobotSessionType Version Source
                   DebugModeExpirationDate InstallationId Platform EndpointDetection""",
}
OPERATIONS = {
    NS: {"StartJobs": "Jobs", "StopJobs": "Jobs", "StopJob": "Jobs",
         "RestartJob": "Jobs", "ValidateExistingJob": "Jobs", "ValidateDynamicJob": "Jobs",
         "GetFiltered": "Assets", "GetAssetsAcrossFolders": "Assets",
         "ShareToFolders": "Assets", "GetFoldersForAsset": "Assets",
         "GetRobotAssetByNameForRobotKey": "Assets", "GetRobotAssetByRobotId": "Assets",
         "SetRobotAssetByRobotKey": "Assets",
         "UploadPackage": ("Libraries", "Processes"),
         "DownloadPackage": ("Libraries", "Processes"),
         "GetProcessVersions": "Processes", "GetArguments": "Processes", "SetArguments": "Processes",
         "GetVersions": "Libraries",
         "UpdateToSpecificPackageVersion": "Releases", "UpdateToLatestPackageVersion": "Releases",
         "UpdateToLatestPackageVersionBulk": "Releases", "RollbackToPreviousReleaseVersion": "Releases",
         "GetAssignedMachines": "Machines", "DeleteBulk": "Machines", "GetRuntimesForFolder": "Machines",
         "GetGlobalSessions": "Sessions", "GetMachineSessions": "Sessions",
         "GetMachineSessionRuntimes": "Sessions", "GetMachineSessionRuntimesByFolderId": "Sessions",
         "DeleteInactiveUnattendedSessions": "Sessions",
         "GetTotalCount": "RobotLogs",
         "GetAuthenticationSettings": "Settings", "GetWebSettings": "Settings",
         "GetLicense": "Settings", "GetTimezones": "Settings", "GetLanguages": "Settings",
         "GetUsersForRole": "Roles", "GetUserIdsForRole": "Roles", "SetUsers": "Roles",
         "GetCurrentUser": "Users", "GetCurrentPermissions": "Users", "AssignRoles": "Users",
         "ToggleRole": "Users", "ToggleOrganizationUnit": "Users", "SetActive": "Users",
         "ChangePassword": "Users", "UpdatePassword": "Users", "ChangeCulture": "Users",
         "ChangeUserCulture": "Users",
         "MoveFolder": "Folders", "GetByKey": "Folders", "AssignUsers": "Folders",
         "RemoveUserFromFolder": "Folders", "GetUsersForFolder": "Folders", "GetMachinesForFolder": "Folders",
         "GetAvailableCredentialStoreTypes": "CredentialStores",
         "GetDefaultStoreForResourceType": "CredentialStores",
         "SetDefaultStoreForResourceType": "CredentialStores",
         "CalendarExists": "Calendars",
         "SetEnabled": "ProcessSchedules", "Activate": "ProcessSchedules",
         "ValidateProcessSchedule": "ProcessSchedules", "GetRobotIdsForSchedule": "ProcessSchedules"},
    "UiPathODataSvc": {
        "AddQueueItem": "Queues",
        "StartTransaction": "Queues",
        "SetTransactionProgress": "QueueItems",
        "SetTransactionResult": "Queues",
        "GetItemProcessingHistory": "QueueItems",
    },
}


def native_model(original):
    container_name = original["$EntityContainer"]
    namespace, name = container_name.rsplit(".", 1)
    source = original[namespace][name]
    container = {"$Kind": "EntityContainer"}
    output = {"$Version": original["$Version"], "$EntityContainer": container_name, namespace: {name: container}}
    fields = {source[entity]["$Type"]: set(names.split()) for entity, names in FIELDS.items()}
    pending = set()

    def referenced(node):
        if isinstance(node, dict):
            for key, value in node.items():
                if key in ("$Type", "$BaseType") and not value.startswith("Edm."):
                    pending.add(value)
                else:
                    referenced(value)
        elif isinstance(node, list):
            for value in node:
                referenced(value)

    for entity in ENTITIES:
        declaration = {k: v for k, v in source[entity].items() if k in ("$Collection", "$Type")}
        container[entity] = declaration
        referenced(declaration)
    for ns, descriptors in OPERATIONS.items():
        for operation, entity in descriptors.items():
            targets = (entity,) if isinstance(entity, str) else entity
            allowed = {source[item]["$Type"] for item in targets}
            bound = [op for op in original[ns][operation] if op["$Parameter"][0]["$Type"] in allowed]
            if len(bound) != len(targets):
                raise ValueError(f"Expected {len(targets)} {operation} bound to {targets}, got {len(bound)}")
            output.setdefault(ns, {})[operation] = bound
            referenced(bound)

    while pending:
        full_name = min(pending)
        pending.remove(full_name)
        ns, short = full_name.rsplit(".", 1)
        members = output.setdefault(ns, {})
        if short in members:
            continue
        declaration = original[ns][short]
        selected = fields.get(full_name)
        if selected and not selected.issubset(declaration):
            raise ValueError(f"Unknown properties of {short}: {selected.difference(declaration)}")
        members[short] = {k: v for k, v in declaration.items()
                          if (k.startswith("$") or selected is None or k in selected)
                          and not (isinstance(v, dict) and v.get("$Kind") == "NavigationProperty")}
        referenced(members[short])
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path, help="JSON CSDL captured from the reference 23.4 deployment")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    model = native_model(json.loads(args.capture.read_bytes()))
    args.output.write_text(json.dumps(model, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

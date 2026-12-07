-- Structural fixture for the Rust SQL integration tests against UiPath 23.4.
-- Contains only table metadata, constraints and indexes within the tested subset.
-- Synthetic rows are populated by the existing test seed scripts.
SET QUOTED_IDENTIFIER ON;
SET ANSI_NULLS ON;
SET ANSI_PADDING ON;
SET ANSI_WARNINGS ON;
SET ARITHABORT ON;
SET CONCAT_NULL_YIELDS_NULL ON;
SET NUMERIC_ROUNDABORT OFF;
EXEC(N'CREATE SCHEMA [identity]');
EXEC(N'CREATE SCHEMA [resx]');
GO

CREATE TABLE [dbo].[AssetOrganizationUnits] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [IsDeleted] bit NOT NULL,
    [TenantId] int NOT NULL,
    [Name] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [OrganizationUnitId] bigint NOT NULL,
    [AssetId] bigint NOT NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL
);

CREATE TABLE [dbo].[Assets] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Name] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [TenantId] int NOT NULL,
    [CanBeDeleted] bit NOT NULL,
    [ValueScope] int NOT NULL,
    [ValueType] int NOT NULL,
    [OrganizationUnitId] bigint NULL,
    [Description] nvarchar(250) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [Key] uniqueidentifier NOT NULL DEFAULT (newid()),
    [Encrypted] bit NOT NULL DEFAULT ((0))
);

CREATE TABLE [dbo].[AssetTags] (
    [AssetId] bigint NOT NULL,
    [TagId] bigint NOT NULL
);

CREATE TABLE [dbo].[AssetValues] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [AssetId] bigint NOT NULL,
    [RobotId] bigint NULL,
    [ReleaseId] bigint NULL,
    [Value] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ExternalName] nvarchar(450) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [CredentialStoreId] bigint NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [UserId] bigint NULL,
    [MachineId] bigint NULL
);

CREATE TABLE [dbo].[JobEvents] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [OrganizationUnitId] bigint NOT NULL,
    [ReleaseId] bigint NULL,
    [RobotId] bigint NULL,
    [HostMachineName] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [JobId] bigint NOT NULL,
    [Action] int NOT NULL,
    [State] int NOT NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [CorrelationId] uniqueidentifier NULL,
    [Info] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [MachineContext] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [PreviousState] int NULL
);

CREATE TABLE [dbo].[Jobs] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [OrganizationUnitId] bigint NOT NULL DEFAULT ((0)),
    [Key] uniqueidentifier NOT NULL,
    [StartTime] datetime NULL,
    [EndTime] datetime NULL,
    [State] int NOT NULL,
    [RobotId] bigint NULL,
    [ReleaseId] bigint NULL,
    [Source] int NOT NULL,
    [StartingScheduleId] bigint NULL,
    [BatchExecutionKey] uniqueidentifier NOT NULL,
    [Info] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Type] int NOT NULL DEFAULT ((0)),
    [InputArguments] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [OutputArguments] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [HostMachineName] nvarchar(255) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [PersistenceId] uniqueidentifier NULL,
    [ResumeVersion] int NULL,
    [SuspendBlobType] int NULL,
    [PersistenceLocationVersion] int NULL,
    [StopStrategy] int NULL,
    [ReleaseVersionId] bigint NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [EntryPointPath] nvarchar(512) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [JobPriority] int NOT NULL DEFAULT ((0)),
    [RuntimeType] int NULL,
    [MachineId] bigint NULL,
    [RequiresUserInteraction] bit NOT NULL DEFAULT ((1)),
    [ServiceUserName] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ResumeTime] datetime NULL,
    [Reference] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL DEFAULT (''),
    [ProcessType] int NOT NULL DEFAULT ((1)),
    [ProfilingOptions] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ResumeOnSameContext] bit NOT NULL DEFAULT ((0)),
    [TargetFramework] int NOT NULL DEFAULT ((0)),
    [LocalSystemAccount] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [SpecificPriorityValue] int NULL DEFAULT ((45)),
    [VideoOptions] int NOT NULL DEFAULT ((0)),
    [InstallationId] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [HostMachineIdentifier] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [RunAsMe] bit NOT NULL DEFAULT ((0)),
    [MaxExpectedRunningTimeSeconds] bigint NULL,
    [MaxExpectedPendingTimeSeconds] bigint NULL,
    [ReleaseOverwritesVersionId] bigint NULL,
    [UserOverwritesVersionId] bigint NULL,
    [ServerlessJobType] int NULL
);

CREATE TABLE [dbo].[Ledger] (
    [LedgerId] bigint IDENTITY(1,1) NOT NULL,
    [EntityId] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [EntityName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [CorrelationId] uniqueidentifier NULL,
    [CustomData] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [State] int NOT NULL,
    [CreationTime] datetime NOT NULL,
    [TenantId] int NULL,
    [EventName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [TenantKey] uniqueidentifier NULL,
    [UserKey] uniqueidentifier NULL
);

CREATE TABLE [dbo].[LedgerDeliveries] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [LedgerId] bigint NOT NULL,
    [SubscriberId] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ClientId] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Lease] datetime NOT NULL,
    [CreatedTime] datetime NOT NULL,
    [LastUpdatedTime] datetime NOT NULL,
    [VisibleAfter] datetime NOT NULL,
    [Retries] int NOT NULL
);

CREATE TABLE [dbo].[OrganizationUnits] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NULL,
    [ParentId] bigint NULL,
    [Code] nvarchar(95) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [DisplayName] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [ProvisionType] int NOT NULL DEFAULT ((0)),
    [PermissionModel] int NOT NULL DEFAULT ((0)),
    [Description] nvarchar(500) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [FullyQualifiedName] nvarchar(903) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Discriminator] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL DEFAULT ('UiOrganizationUnit'),
    [Type] int NOT NULL DEFAULT ((0)),
    [IsActive] bit NOT NULL DEFAULT ((1)),
    [FullyQualifiedNameOrderable] AS ((replace([FullyQualifiedName],N'/',nchar((0)))) collate Latin1_General_100_BIN),
    [Key] uniqueidentifier NOT NULL DEFAULT (newid()),
    [ParentKey] uniqueidentifier NULL,
    [OwnerId] bigint NULL
);

CREATE TABLE [dbo].[PackageEntryPoints] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [PackageMetadataId] bigint NOT NULL,
    [UniqueId] uniqueidentifier NOT NULL,
    [Path] nvarchar(260) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [InputArguments] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [OutputArguments] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL
);

CREATE TABLE [dbo].[Permissions] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NULL,
    [Name] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [IsGranted] bit NOT NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [UserId] bigint NULL,
    [RoleId] int NULL,
    [Discriminator] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL
);

CREATE TABLE [dbo].[ProcessSchedules] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Name] nvarchar(255) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Enabled] bit NOT NULL,
    [OrganizationUnitId] bigint NOT NULL DEFAULT ((0)),
    [TenantId] int NOT NULL,
    [ReleaseId] bigint NOT NULL,
    [StartProcessCron] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [StartStrategy] int NOT NULL,
    [StartProcessCronDetails] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [StopProcessExpression] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [StopStrategy] int NULL DEFAULT ((2)),
    [ExternalJobKey] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [TimeZoneId] nvarchar(80) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL DEFAULT ('UTC'),
    [UseCalendar] bit NOT NULL DEFAULT ((0)),
    [CalendarId] bigint NULL,
    [StopProcessDate] datetime NULL,
    [InputArguments] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [QueueDefinitionId] bigint NULL,
    [ItemsActivationThreshold] bigint NOT NULL DEFAULT ((1)),
    [ItemsPerJobActivationTarget] bigint NOT NULL DEFAULT ((1)),
    [MaxJobsForActivation] int NOT NULL DEFAULT ((1)),
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [JobPriority] int NULL,
    [RuntimeType] int NULL,
    [TotalSuccessful] int NOT NULL DEFAULT ((0)),
    [CurrentConsecutiveSuccessful] int NOT NULL DEFAULT ((0)),
    [LastSuccessfulTime] datetime NULL,
    [TotalFailures] int NOT NULL DEFAULT ((0)),
    [CurrentConsecutiveFailures] int NOT NULL DEFAULT ((0)),
    [LastFailureTime] datetime NULL,
    [ResumeOnSameContext] bit NOT NULL DEFAULT ((0)),
    [KillProcessExpression] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Key] uniqueidentifier NOT NULL DEFAULT (newid()),
    [Description] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [SpecificPriorityValue] int NULL,
    [ExternalJobKeyScheduler] uniqueidentifier NULL,
    [AlertPendingExpression] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [RunAsMe] bit NOT NULL DEFAULT ((0)),
    [AlertRunningExpression] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [dbo].[QueueDefinitions] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [OrganizationUnitId] bigint NULL,
    [TenantId] int NOT NULL,
    [Name] nvarchar(50) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Description] nvarchar(250) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [MaxNumberOfRetries] int NOT NULL,
    [AcceptAutomaticallyRetry] bit NOT NULL,
    [EnforceUniqueReference] bit NOT NULL DEFAULT ((0)),
    [SpecificDataJsonSchema] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [OutputDataJsonSchema] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [AnalyticsDataJsonSchema] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [SlaInMinutes] int NOT NULL DEFAULT ((0)),
    [RiskSlaInMinutes] int NOT NULL DEFAULT ((0)),
    [ReleaseId] bigint NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [Key] uniqueidentifier NOT NULL DEFAULT (newid()),
    [Encrypted] bit NOT NULL DEFAULT ((0))
);

CREATE TABLE [dbo].[QueueDefinitionTags] (
    [QueueDefinitionId] bigint NOT NULL,
    [TagId] bigint NOT NULL
);

CREATE TABLE [dbo].[QueueItemEvents] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [OrganizationUnitId] bigint NULL,
    [QueueItemId] bigint NOT NULL,
    [TimeStamp] datetime NOT NULL,
    [Action] int NOT NULL,
    [UserId] bigint NULL,
    [Status] int NOT NULL,
    [ReviewStatus] int NOT NULL,
    [ReviewerUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [IsDeleted] bit NOT NULL DEFAULT ((0)),
    [QueueDefinitionId] bigint NULL,
    [ExternalClientId] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [dbo].[QueueItems] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Priority] int NOT NULL,
    [DeferDate] datetime NULL,
    [HasDueDate] bit NOT NULL DEFAULT ((0)),
    [DueDate] datetime NULL,
    [QueueDefinitionId] bigint NOT NULL,
    [Key] uniqueidentifier NOT NULL,
    [Reference] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Status] int NOT NULL,
    [ReviewStatus] int NOT NULL,
    [RobotId] bigint NULL,
    [ProcessingExceptionReason] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ProcessingExceptionDetails] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ProcessingExceptionAssociatedImageFilePath] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ProcessingExceptionCreationTime] datetime NULL,
    [ProcessingExceptionType] int NULL,
    [StartProcessing] datetime NULL,
    [EndProcessing] datetime NULL,
    [SecondsInPreviousAttempts] int NOT NULL,
    [AncestorId] bigint NULL,
    [RetryNumber] int NOT NULL,
    [SpecificData] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Progress] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Output] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [AnalyticsData] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [TenantId] int NOT NULL,
    [RowVersion] timestamp NOT NULL,
    [OrganizationUnitId] bigint NULL,
    [ReviewerUserId] bigint NULL,
    [CreatorJobId] bigint NULL,
    [ExecutorJobId] bigint NULL,
    [RiskSlaDate] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [HasRiskSlaDate] AS (CONVERT([bit],case when [RiskSlaDate] IS NULL then (0) else (1) end)),
    [IsDeleted] bit NOT NULL DEFAULT ((0)),
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [Encrypted] bit NOT NULL DEFAULT ((0))
);

CREATE TABLE [dbo].[QueueItemUniqueReferences] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [QueueDefinitionId] bigint NOT NULL,
    [TenantId] int NOT NULL,
    [Reference] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [dbo].[QueueOrganizationUnits] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [QueueName] nvarchar(50) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [QueueDefinitionId] bigint NOT NULL,
    [OrganizationUnitId] bigint NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeletionTime] datetime NULL,
    [DeleterUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL
);

CREATE TABLE [dbo].[Releases] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [OrganizationUnitId] bigint NOT NULL DEFAULT ((0)),
    [Key] uniqueidentifier NOT NULL,
    [Name] nvarchar(201) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Description] nvarchar(500) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ProcessKey] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Unattended] bit NOT NULL,
    [AllowMultiInstance] bit NOT NULL,
    [EnvironmentId] bigint NULL,
    [InputArguments] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ProcessSettings] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [AutoUpdate] bit NOT NULL DEFAULT ((0)),
    [JobPriority] int NOT NULL DEFAULT ((0)),
    [ProcessType] int NOT NULL DEFAULT ((0)),
    [SupportsMultipleEntryPoints] bit NOT NULL DEFAULT ((0)),
    [RequiresUserInteraction] bit NOT NULL DEFAULT ((1)),
    [FeedId] uniqueidentifier NULL,
    [EntryPointId] bigint NULL,
    [TargetFramework] int NOT NULL DEFAULT ((0)),
    [IsAttended] bit NULL,
    [SpecificPriorityValue] int NULL DEFAULT ((45)),
    [RobotSize] int NULL,
    [RemoteControlAccess] int NOT NULL DEFAULT ((0)),
    [VideoRecordingSettings] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [AutomationHubIdeaUrl] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [dbo].[ReleaseVersions] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [ReleaseId] bigint NOT NULL,
    [VersionNumber] nvarchar(50) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [PrefferedRobotSize] int NULL,
    [PackageMetadataId] bigint NULL
);

CREATE TABLE [dbo].[Robots] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [OrganizationUnitId] bigint NULL,
    [Key] nvarchar(255) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [LicenseKey] nvarchar(255) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Name] nvarchar(255) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [UserName] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Type] int NOT NULL,
    [HostingType] int NOT NULL DEFAULT ((0)),
    [ProvisionType] int NOT NULL DEFAULT ((0)),
    [RobotDescription] nvarchar(500) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ExecutionSettingsData] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Version] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [MachineId] bigint NULL,
    [UserId] bigint NULL,
    [IsExternalLicensed] bit NOT NULL DEFAULT ((0)),
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [Enabled] bit NOT NULL DEFAULT ((1)),
    [LimitConcurrentExecution] bit NOT NULL DEFAULT ((0)),
    [NormalizedUserName] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL DEFAULT ('')
);

CREATE TABLE [dbo].[Roles] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Groups] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [NormalizedName] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [TenantId] int NULL,
    [Name] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [DisplayName] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [IsStatic] bit NOT NULL,
    [IsDefault] bit NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [ConcurrencyStamp] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Type] int NULL
);

CREATE TABLE [dbo].[Tags] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [Name] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Value] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [DisplayName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [DisplayValue] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [dbo].[Tenants] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [AcceptedDomains] nvarchar(1024) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Key] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL DEFAULT (newid()),
    [EditionId] int NULL,
    [TenancyName] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Name] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ConnectionString] nvarchar(1024) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [IsActive] bit NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [AccountId] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [dbo].[UserOrganizationUnits] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NULL,
    [UserId] bigint NOT NULL,
    [OrganizationUnitId] bigint NOT NULL,
    [IsDeleted] bit NOT NULL DEFAULT ((0)),
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [RoleId] int NULL,
    [DeletionTime] datetime NULL,
    [DeleterUserId] bigint NULL,
    [Discriminator] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL DEFAULT ('UiUserOrganizationUnitRole')
);

CREATE TABLE [dbo].[UserRoles] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NULL,
    [UserId] bigint NOT NULL,
    [RoleId] int NOT NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL
);

CREATE TABLE [dbo].[Users] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Type] int NOT NULL DEFAULT ((0)),
    [ProvisionType] int NOT NULL DEFAULT ((0)),
    [LicenseType] int NULL,
    [IsExternalLicensed] bit NOT NULL DEFAULT ((0)),
    [Name] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Surname] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [EmailAddress] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [NormalizedEmailAddress] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Key] uniqueidentifier NOT NULL,
    [LastPasswordChangeDate] datetime NULL DEFAULT (getutcdate()),
    [LastLoginTime] datetime NULL,
    [IsFirstLogin] bit NOT NULL DEFAULT ((0)),
    [AllowedSessions] int NOT NULL DEFAULT ((0)),
    [BypassBasicAuthRestriction] bit NOT NULL DEFAULT ((0)),
    [GroupIds] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [NormalizedUserName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [AuthenticationSource] nvarchar(64) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [UserName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [TenantId] int NULL,
    [Password] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [EmailConfirmationCode] nvarchar(328) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [PasswordResetCode] nvarchar(328) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [LockoutEndDateUtc] datetime NULL,
    [AccessFailedCount] int NOT NULL DEFAULT ((0)),
    [IsLockoutEnabled] bit NOT NULL DEFAULT ((0)),
    [PhoneNumber] nvarchar(32) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [IsPhoneNumberConfirmed] bit NOT NULL DEFAULT ((0)),
    [SecurityStamp] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [IsTwoFactorEnabled] bit NOT NULL DEFAULT ((0)),
    [IsEmailConfirmed] bit NOT NULL,
    [IsActive] bit NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [ConcurrencyStamp] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [MayHavePersonalWorkspace] bit NOT NULL DEFAULT ((0)),
    [RestrictToPersonalWorkspace] bit NOT NULL DEFAULT ((0)),
    [LastSynchronizationTime] datetime NULL,
    [ExternalClientId] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [dbo].[WebhookEvents] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [WebhookId] bigint NOT NULL,
    [EventType] nvarchar(50) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL
);

CREATE TABLE [dbo].[Webhooks] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TenantId] int NOT NULL,
    [Url] nvarchar(2000) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Enabled] bit NOT NULL,
    [Secret] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [AllowInsecureSsl] bit NOT NULL,
    [SubscribeToAllEvents] bit NOT NULL,
    [IsDeleted] bit NOT NULL,
    [DeleterUserId] bigint NULL,
    [DeletionTime] datetime NULL,
    [LastModificationTime] datetime NULL,
    [LastModifierUserId] bigint NULL,
    [CreationTime] datetime NOT NULL,
    [CreatorUserId] bigint NULL,
    [Key] uniqueidentifier NULL,
    [Name] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Description] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [identity].[ApiResources] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Enabled] bit NOT NULL,
    [Name] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [DisplayName] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Description] nvarchar(1000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Created] datetime2(7) NOT NULL,
    [Updated] datetime2(7) NULL,
    [LastAccessed] datetime2(7) NULL,
    [NonEditable] bit NOT NULL,
    [AllowedAccessTokenSigningAlgorithms] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ShowInDiscoveryDocument] bit NOT NULL DEFAULT (CONVERT([bit],(0))),
    [RequireResourceIndicator] bit NOT NULL DEFAULT (CONVERT([bit],(0)))
);

CREATE TABLE [identity].[ApiResourceScopes] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Scope] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ApiResourceId] int NOT NULL
);

CREATE TABLE [identity].[ApiResourceSecrets] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [ApiResourceId] int NOT NULL,
    [Description] nvarchar(1000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Value] nvarchar(4000) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Expiration] datetime2(7) NULL,
    [Type] nvarchar(250) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Created] datetime2(7) NOT NULL
);

CREATE TABLE [identity].[ApiScopes] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Name] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [DisplayName] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Description] nvarchar(1000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Required] bit NOT NULL,
    [Emphasize] bit NOT NULL,
    [ShowInDiscoveryDocument] bit NOT NULL,
    [ApiResourceId] int NULL,
    [Enabled] bit NOT NULL DEFAULT (CONVERT([bit],(1))),
    [Created] datetime2(7) NOT NULL DEFAULT ('0001-01-01T00:00:00.0000000'),
    [LastAccessed] datetime2(7) NULL,
    [NonEditable] bit NOT NULL DEFAULT (CONVERT([bit],(0))),
    [Updated] datetime2(7) NULL
);

CREATE TABLE [identity].[AspNetUsers] (
    [Id] uniqueidentifier NOT NULL,
    [UserName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [NormalizedUserName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Email] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [NormalizedEmail] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [EmailConfirmed] bit NOT NULL,
    [PasswordHash] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [SecurityStamp] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ConcurrencyStamp] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [PhoneNumber] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [PhoneNumberConfirmed] bit NOT NULL,
    [TwoFactorEnabled] bit NOT NULL,
    [LockoutEnd] datetimeoffset(7) NULL,
    [LockoutEnabled] bit NOT NULL,
    [AccessFailedCount] int NOT NULL,
    [MasterPartitionId] int NOT NULL,
    [Type] int NOT NULL,
    [IsDeleted] bit NOT NULL,
    [IsFirstLogin] bit NOT NULL,
    [IsActive] bit NOT NULL,
    [Name] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Surname] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [CreationTime] datetime2(7) NOT NULL,
    [LastModificationTime] datetime2(7) NULL,
    [LastLoginTime] datetime2(7) NULL,
    [DeletionTime] datetime2(7) NULL,
    [LastPasswordChangeTime] datetime2(7) NULL,
    [LegacyId] bigint IDENTITY(1,1) NOT NULL,
    [BypassBasicAuthRestriction] bit NOT NULL DEFAULT (CONVERT([bit],(0))),
    [InvitationAccepted] bit NOT NULL DEFAULT (CONVERT([bit],(0))),
    [DirectoryId] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [City] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [CompanyName] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Department] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [JobTitle] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [DirectoryUsername] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [DisplayName] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [identity].[ClientClaims] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Type] nvarchar(250) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Value] nvarchar(250) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ClientId] int NOT NULL
);

CREATE TABLE [identity].[ClientDetails] (
    [ClientId] int NOT NULL,
    [PartitionId] int NOT NULL,
    [IsDeleted] bit NOT NULL,
    [TemplateType] int NULL
);

CREATE TABLE [identity].[ClientGrantTypes] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [GrantType] nvarchar(250) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ClientId] int NOT NULL
);

CREATE TABLE [identity].[ClientPostLogoutRedirectUris] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [PostLogoutRedirectUri] nvarchar(400) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ClientId] int NOT NULL
);

CREATE TABLE [identity].[ClientRedirectUris] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [RedirectUri] nvarchar(400) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ClientId] int NOT NULL
);

CREATE TABLE [identity].[Clients] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Enabled] bit NOT NULL,
    [ClientId] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ProtocolType] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [RequireClientSecret] bit NOT NULL,
    [ClientName] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Description] nvarchar(1000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [ClientUri] nvarchar(2000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [LogoUri] nvarchar(2000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [RequireConsent] bit NOT NULL,
    [AllowRememberConsent] bit NOT NULL,
    [AlwaysIncludeUserClaimsInIdToken] bit NOT NULL,
    [RequirePkce] bit NOT NULL,
    [AllowPlainTextPkce] bit NOT NULL,
    [AllowAccessTokensViaBrowser] bit NOT NULL,
    [FrontChannelLogoutUri] nvarchar(2000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [FrontChannelLogoutSessionRequired] bit NOT NULL,
    [BackChannelLogoutUri] nvarchar(2000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [BackChannelLogoutSessionRequired] bit NOT NULL,
    [AllowOfflineAccess] bit NOT NULL,
    [IdentityTokenLifetime] int NOT NULL,
    [AccessTokenLifetime] int NOT NULL,
    [AuthorizationCodeLifetime] int NOT NULL,
    [ConsentLifetime] int NULL,
    [AbsoluteRefreshTokenLifetime] int NOT NULL,
    [SlidingRefreshTokenLifetime] int NOT NULL,
    [RefreshTokenUsage] int NOT NULL,
    [UpdateAccessTokenClaimsOnRefresh] bit NOT NULL,
    [RefreshTokenExpiration] int NOT NULL,
    [AccessTokenType] int NOT NULL,
    [EnableLocalLogin] bit NOT NULL,
    [IncludeJwtId] bit NOT NULL,
    [AlwaysSendClientClaims] bit NOT NULL,
    [ClientClaimsPrefix] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [PairWiseSubjectSalt] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Created] datetime2(7) NOT NULL,
    [Updated] datetime2(7) NULL,
    [LastAccessed] datetime2(7) NULL,
    [UserSsoLifetime] int NULL,
    [UserCodeType] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [DeviceCodeLifetime] int NOT NULL,
    [NonEditable] bit NOT NULL,
    [AllowedIdentityTokenSigningAlgorithms] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [RequireRequestObject] bit NOT NULL DEFAULT (CONVERT([bit],(0))),
    [CibaLifetime] int NULL,
    [CoordinateLifetimeWithUserSession] bit NULL,
    [PollingInterval] int NULL
);

CREATE TABLE [identity].[ClientScopes] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Scope] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [ClientId] int NOT NULL
);

CREATE TABLE [identity].[ClientSecrets] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Description] nvarchar(2000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Value] nvarchar(4000) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Expiration] datetime2(7) NULL,
    [Type] nvarchar(250) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Created] datetime2(7) NOT NULL,
    [ClientId] int NOT NULL
);

CREATE TABLE [identity].[Groups] (
    [Id] uniqueidentifier NOT NULL,
    [PartitionId] int NOT NULL,
    [Name] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [CreationTime] datetime2(7) NOT NULL,
    [LastModificationTime] datetime2(7) NULL,
    [DeletionTime] datetime2(7) NULL,
    [IsDeleted] bit NOT NULL
);

CREATE TABLE [identity].[IdentityResources] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Enabled] bit NOT NULL,
    [Name] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [DisplayName] nvarchar(200) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Description] nvarchar(1000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Required] bit NOT NULL,
    [Emphasize] bit NOT NULL,
    [ShowInDiscoveryDocument] bit NOT NULL,
    [Created] datetime2(7) NOT NULL,
    [Updated] datetime2(7) NULL,
    [NonEditable] bit NOT NULL
);

CREATE TABLE [identity].[Partitions] (
    [Id] int IDENTITY(1,1) NOT NULL,
    [Type] int NOT NULL,
    [GlobalId] uniqueidentifier NOT NULL,
    [Status] int NOT NULL,
    [AllowedIdp] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Language] nvarchar(84) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Name] nvarchar(512) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [IsKeyInKms] bit NOT NULL DEFAULT (CONVERT([bit],(0)))
);

CREATE TABLE [identity].[UserGroups] (
    [UserId] uniqueidentifier NOT NULL,
    [GroupId] uniqueidentifier NOT NULL,
    [PartitionId] int NOT NULL DEFAULT ((0))
);

CREATE TABLE [identity].[UserPartitions] (
    [UserId] uniqueidentifier NOT NULL,
    [PartitionId] int NOT NULL,
    [CreationTime] datetime2(7) NOT NULL DEFAULT ('0001-01-01T00:00:00.0000000')
);

CREATE TABLE [resx].[Entities] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [EntityKey] uniqueidentifier NOT NULL,
    [EntityType] nvarchar(450) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NULL,
    [UserKey] uniqueidentifier NULL,
    [DisplayName] nvarchar(450) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Description] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Timestamp] datetime2(7) NOT NULL,
    [Source] nvarchar(100) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL DEFAULT (N''),
    [Scope] int NOT NULL,
    [SearchState] int NOT NULL DEFAULT ((0))
);

CREATE TABLE [resx].[EntityDependencies] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [EntityId] bigint NOT NULL,
    [DependsOnId] bigint NOT NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NULL
);

CREATE TABLE [resx].[EntityFolders] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [FolderId] bigint NOT NULL,
    [EntityId] bigint NOT NULL,
    [FolderKey] uniqueidentifier NULL,
    [EntityKey] uniqueidentifier NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NOT NULL
);

CREATE TABLE [resx].[EntityTags] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [TagId] bigint NOT NULL,
    [EntityId] bigint NOT NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NULL
);

CREATE TABLE [resx].[Folders] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Key] uniqueidentifier NOT NULL,
    [DisplayName] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Code] nvarchar(128) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Timestamp] datetime2(7) NOT NULL,
    [UserKey] uniqueidentifier NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NOT NULL,
    [FullyQualifiedName] nvarchar(1000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Type] int NOT NULL DEFAULT ((0))
);

CREATE TABLE [resx].[Ledger] (
    [LedgerId] bigint IDENTITY(1,1) NOT NULL,
    [EntityId] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [EntityName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [EventName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [CorrelationId] uniqueidentifier NULL,
    [CustomData] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [State] int NOT NULL,
    [CreationTime] datetime2(7) NOT NULL,
    [TenantId] int NULL,
    [TenantKey] uniqueidentifier NULL,
    [UserKey] uniqueidentifier NULL
);

CREATE TABLE [resx].[TagLabels] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Key] uniqueidentifier NOT NULL,
    [DisplayName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [NormalizedName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Type] int NOT NULL,
    [Timestamp] datetime2(7) NOT NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NULL,
    [DataType] int NOT NULL DEFAULT ((0)),
    [Description] nvarchar(2000) COLLATE SQL_Latin1_General_CP1_CI_AS NULL,
    [Regex] nvarchar(max) COLLATE SQL_Latin1_General_CP1_CI_AS NULL
);

CREATE TABLE [resx].[Tags] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Key] uniqueidentifier NOT NULL,
    [NormalizedName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [NormalizedValue] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Timestamp] datetime2(7) NOT NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NULL,
    [DisplayName] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Type] int NOT NULL DEFAULT ((0)),
    [DisplayValue] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL
);

CREATE TABLE [resx].[TagValues] (
    [Id] bigint IDENTITY(1,1) NOT NULL,
    [Key] uniqueidentifier NOT NULL,
    [DisplayValue] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [NormalizedValue] nvarchar(256) COLLATE SQL_Latin1_General_CP1_CI_AS NOT NULL,
    [Timestamp] datetime2(7) NOT NULL,
    [AccountKey] uniqueidentifier NOT NULL,
    [TenantKey] uniqueidentifier NULL,
    [TagLabelId] bigint NOT NULL
);
GO

ALTER TABLE [dbo].[AssetOrganizationUnits] ADD CONSTRAINT [PK_dbo.AssetOrganizationUnits] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_OrganizationUnitId_AssetId_DeletionTime] ON [dbo].[AssetOrganizationUnits] ([OrganizationUnitId], [AssetId], [DeletionTime]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_AssetOrganizationUnits_TenantId_DeletionTime_OrganizationUnitId_Name] ON [dbo].[AssetOrganizationUnits] ([TenantId], [DeletionTime], [OrganizationUnitId], [Name]) INCLUDE ([AssetId]);
CREATE NONCLUSTERED INDEX [IX_AssetOrganizationUnits_TenantId_IsDeleted_OrganizationUnitId] ON [dbo].[AssetOrganizationUnits] ([TenantId], [IsDeleted], [OrganizationUnitId]) INCLUDE ([AssetId], [Name]);
CREATE NONCLUSTERED INDEX [IX_AssetId] ON [dbo].[AssetOrganizationUnits] ([AssetId]);
ALTER TABLE [dbo].[Assets] ADD CONSTRAINT [PK_dbo.Assets] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_Assets_TenantId_IsDeleted] ON [dbo].[Assets] ([TenantId], [IsDeleted]) INCLUDE ([Name], [Description]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_AssetKey] ON [dbo].[Assets] ([Key]);
ALTER TABLE [dbo].[AssetTags] ADD CONSTRAINT [PK_dbo.AssetTags] PRIMARY KEY CLUSTERED ([AssetId], [TagId]);
CREATE NONCLUSTERED INDEX [IX_AssetId] ON [dbo].[AssetTags] ([AssetId]);
CREATE NONCLUSTERED INDEX [IX_TagId] ON [dbo].[AssetTags] ([TagId]);
ALTER TABLE [dbo].[AssetValues] ADD CONSTRAINT [PK_dbo.AssetValues] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_AssetId] ON [dbo].[AssetValues] ([AssetId]);
CREATE NONCLUSTERED INDEX [IX_RobotId] ON [dbo].[AssetValues] ([RobotId]);
CREATE NONCLUSTERED INDEX [IX_ReleaseId] ON [dbo].[AssetValues] ([ReleaseId]);
CREATE NONCLUSTERED INDEX [IX_CredentialStoreId] ON [dbo].[AssetValues] ([CredentialStoreId]);
CREATE NONCLUSTERED INDEX [IX_UserId] ON [dbo].[AssetValues] ([UserId]);
CREATE NONCLUSTERED INDEX [IX_MachineId] ON [dbo].[AssetValues] ([MachineId]);
ALTER TABLE [dbo].[JobEvents] ADD CONSTRAINT [PK_dbo.JobEvents] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_JobEvents_CreatorUserId] ON [dbo].[JobEvents] ([CreatorUserId]);
CREATE NONCLUSTERED INDEX [IX_JobEvents_TenantId] ON [dbo].[JobEvents] ([TenantId]);
CREATE NONCLUSTERED INDEX [IX_JobEvents_JobId] ON [dbo].[JobEvents] ([JobId]);
CREATE NONCLUSTERED INDEX [IX_JobEvents_CreationTime] ON [dbo].[JobEvents] ([CreationTime]);
ALTER TABLE [dbo].[Jobs] ADD CONSTRAINT [PK_dbo.Jobs] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Key] ON [dbo].[Jobs] ([Key], [DeletionTime]);
CREATE NONCLUSTERED INDEX [IX_RobotId] ON [dbo].[Jobs] ([RobotId], [State]);
CREATE NONCLUSTERED INDEX [IX_StartingScheduleId] ON [dbo].[Jobs] ([StartingScheduleId]);
CREATE NONCLUSTERED INDEX [IX_ReleaseVersionId] ON [dbo].[Jobs] ([ReleaseVersionId]);
CREATE NONCLUSTERED INDEX [IX_EndTime_StartTime] ON [dbo].[Jobs] ([EndTime], [StartTime]) INCLUDE ([ReleaseId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Jobs_PersistenceId] ON [dbo].[Jobs] ([PersistenceId], [DeletionTime]) INCLUDE ([State]) WHERE ([PersistenceId] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_ReleaseId_INCLUDES] ON [dbo].[Jobs] ([ReleaseId], [State]) INCLUDE ([CreationTime], [StartTime], [EndTime]);
CREATE NONCLUSTERED INDEX [IX_State_TenantId_OrgUnitId_EndTime] ON [dbo].[Jobs] ([TenantId], [OrganizationUnitId], [State], [EndTime]) INCLUDE ([ReleaseId]);
CREATE NONCLUSTERED INDEX [IX_TenantId_OrganizationUnitId_StartingScheduleId] ON [dbo].[Jobs] ([TenantId], [OrganizationUnitId], [StartingScheduleId]);
CREATE NONCLUSTERED INDEX [IX_MachineId] ON [dbo].[Jobs] ([MachineId]);
CREATE NONCLUSTERED INDEX [IX_Pending_SpecificPriorityValue] ON [dbo].[Jobs] ([TenantId], [SpecificPriorityValue] DESC, [Id]) INCLUDE ([State], [RuntimeType], [OrganizationUnitId], [MachineId], [HostMachineName], [RequiresUserInteraction], [ReleaseId], [RobotId], [ServiceUserName], [TargetFramework], [RunAsMe]) WHERE ([State] IN ((0), (8)));
CREATE NONCLUSTERED INDEX [IX_Executing] ON [dbo].[Jobs] ([TenantId], [MachineId]) INCLUDE ([RobotId], [State], [RuntimeType], [HostMachineName], [ServiceUserName], [RequiresUserInteraction], [Type]) WHERE ([State] IN ((1), (2), (3)));
CREATE NONCLUSTERED INDEX [IX_TenantId_BatchExecutionKey_IsDeleted] ON [dbo].[Jobs] ([TenantId], [BatchExecutionKey], [IsDeleted]);
CREATE NONCLUSTERED INDEX [IX_Jobs_Reference] ON [dbo].[Jobs] ([TenantId], [Reference], [OrganizationUnitId]) INCLUDE ([IsDeleted]);
CREATE NONCLUSTERED INDEX [IX_TenantId_OU_ProcessType_CreationTime] ON [dbo].[Jobs] ([TenantId], [ProcessType], [OrganizationUnitId], [CreationTime] DESC) INCLUDE ([IsDeleted], [State]);
CREATE NONCLUSTERED INDEX [IX_Pending_JobsPriority] ON [dbo].[Jobs] ([TenantId], [JobPriority] DESC, [Id]) INCLUDE ([State], [RuntimeType], [OrganizationUnitId], [MachineId], [HostMachineName], [RequiresUserInteraction], [ReleaseId], [RobotId], [ServiceUserName], [TargetFramework], [RunAsMe]) WHERE ([State] IN ((0), (8)));
CREATE NONCLUSTERED INDEX [IX_ReleaseOverwritesVersionId] ON [dbo].[Jobs] ([ReleaseOverwritesVersionId]);
CREATE NONCLUSTERED INDEX [IX_UserOverwritesVersionId] ON [dbo].[Jobs] ([UserOverwritesVersionId]);
ALTER TABLE [dbo].[Ledger] ADD CONSTRAINT [PK_dbo.Ledger] PRIMARY KEY CLUSTERED ([LedgerId]);
CREATE NONCLUSTERED INDEX [X_Unique_NonClusteredIndex_EntityId] ON [dbo].[Ledger] ([EntityId]);
CREATE NONCLUSTERED INDEX [IX_Ledger_CreationTime] ON [dbo].[Ledger] ([CreationTime]);
CREATE NONCLUSTERED INDEX [IX_Unique_NonClusteredIndex_EntityName] ON [dbo].[Ledger] ([EntityName]);
CREATE NONCLUSTERED INDEX [IX_NonClusteredIndex_LedgerId_EntityName] ON [dbo].[Ledger] ([LedgerId], [EntityName]);
ALTER TABLE [dbo].[LedgerDeliveries] ADD CONSTRAINT [PK_dbo.LedgerDeliveries] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [[IX_Unique_NonClusteredIndex_SubscriberId_LedgerId_Deliveries]]] ON [dbo].[LedgerDeliveries] ([SubscriberId], [LedgerId], [ClientId]);
CREATE NONCLUSTERED INDEX [IX_LedgerDeliveries_LastUpdatedTime] ON [dbo].[LedgerDeliveries] ([LastUpdatedTime]);
ALTER TABLE [dbo].[OrganizationUnits] ADD CONSTRAINT [PK_dbo.OrganizationUnits] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_ParentId] ON [dbo].[OrganizationUnits] ([ParentId]);
CREATE NONCLUSTERED INDEX [IX_OrganizationUnitPermissionModel] ON [dbo].[OrganizationUnits] ([PermissionModel], [TenantId]);
CREATE NONCLUSTERED INDEX [IX_OrganizationUnitProvisionType] ON [dbo].[OrganizationUnits] ([ProvisionType], [TenantId]);
CREATE NONCLUSTERED INDEX [IX_FullyQualifiedName] ON [dbo].[OrganizationUnits] ([TenantId], [IsDeleted], [FullyQualifiedName]);
CREATE NONCLUSTERED INDEX [IX_TenantId_ParentId] ON [dbo].[OrganizationUnits] ([TenantId], [ParentId]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_OrganizationUnitDisplayName] ON [dbo].[OrganizationUnits] ([TenantId], [ParentId], [DisplayName], [DeletionTime]);
CREATE NONCLUSTERED INDEX [IX_OwnerId] ON [dbo].[OrganizationUnits] ([OwnerId]);
CREATE NONCLUSTERED INDEX [IX_Key] ON [dbo].[OrganizationUnits] ([Key]) WHERE ([IsDeleted]=(0));
CREATE NONCLUSTERED INDEX [IX_TenantId_IsDeleted_Code] ON [dbo].[OrganizationUnits] ([TenantId], [IsDeleted], [Code]) INCLUDE ([ProvisionType], [PermissionModel], [Type], [IsActive], [OwnerId]);
ALTER TABLE [dbo].[PackageEntryPoints] ADD CONSTRAINT [PK_dbo.PackageEntryPoints] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_PackageMetadataId] ON [dbo].[PackageEntryPoints] ([PackageMetadataId]) INCLUDE ([Path]);
CREATE NONCLUSTERED INDEX [IX_PackageEntryPoints_UniqueId] ON [dbo].[PackageEntryPoints] ([UniqueId]) INCLUDE ([PackageMetadataId], [InputArguments]);
ALTER TABLE [dbo].[Permissions] ADD CONSTRAINT [PK_dbo.Permissions] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_RoleId_Name] ON [dbo].[Permissions] ([RoleId], [Name]);
CREATE NONCLUSTERED INDEX [IX_TenantId_Name] ON [dbo].[Permissions] ([TenantId], [Name]);
CREATE NONCLUSTERED INDEX [IX_IsGranted_Name] ON [dbo].[Permissions] ([TenantId], [IsGranted], [Name], [RoleId]);
ALTER TABLE [dbo].[ProcessSchedules] ADD CONSTRAINT [PK_dbo.ProcessSchedules] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_ReleaseId] ON [dbo].[ProcessSchedules] ([ReleaseId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Name_Tenant_OU_DeletionTime] ON [dbo].[ProcessSchedules] ([Name], [TenantId], [OrganizationUnitId], [DeletionTime]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_QueueDefinitionId] ON [dbo].[ProcessSchedules] ([QueueDefinitionId], [TenantId], [OrganizationUnitId], [IsDeleted]) INCLUDE ([ReleaseId]) WHERE ([QueueDefinitionId] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_ExternalJobKeyScheduler] ON [dbo].[ProcessSchedules] ([ExternalJobKeyScheduler]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ProcessScheduleKey] ON [dbo].[ProcessSchedules] ([Key]);
CREATE NONCLUSTERED INDEX [IX_ProcessSchedules_TenantId_IsDeleted] ON [dbo].[ProcessSchedules] ([TenantId], [IsDeleted]);
ALTER TABLE [dbo].[QueueDefinitions] ADD CONSTRAINT [PK_dbo.QueueDefinitions] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_QueueDefinitions_TenantId_DeletionTime_Name] ON [dbo].[QueueDefinitions] ([TenantId], [DeletionTime], [Name]);
CREATE NONCLUSTERED INDEX [IX_ReleaseId] ON [dbo].[QueueDefinitions] ([ReleaseId]) INCLUDE ([TenantId], [SlaInMinutes]) WHERE ([IsDeleted]=(0) AND [ReleaseId] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_QueueDefinitions_TenantId_IsDeleted_Name] ON [dbo].[QueueDefinitions] ([TenantId], [IsDeleted], [Name]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_QueueDefinitionKey] ON [dbo].[QueueDefinitions] ([Key]);
ALTER TABLE [dbo].[QueueDefinitionTags] ADD CONSTRAINT [PK_dbo.QueueDefinitionTags] PRIMARY KEY CLUSTERED ([QueueDefinitionId], [TagId]);
CREATE NONCLUSTERED INDEX [IX_QueueDefinitionId] ON [dbo].[QueueDefinitionTags] ([QueueDefinitionId]);
CREATE NONCLUSTERED INDEX [IX_TagId] ON [dbo].[QueueDefinitionTags] ([TagId]);
ALTER TABLE [dbo].[QueueItemEvents] ADD CONSTRAINT [PK_dbo.QueueItemEvents] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_UserId] ON [dbo].[QueueItemEvents] ([UserId]);
CREATE NONCLUSTERED INDEX [IX_ReviewerUserId] ON [dbo].[QueueItemEvents] ([ReviewerUserId]);
CREATE NONCLUSTERED INDEX [IX_QueueItemEventsTimestamp] ON [dbo].[QueueItemEvents] ([QueueItemId], [TimeStamp]);
CREATE NONCLUSTERED INDEX [IX_QueueItemEvents_TenantId] ON [dbo].[QueueItemEvents] ([TenantId]);
CREATE NONCLUSTERED INDEX [IX_QueueDefinitionId] ON [dbo].[QueueItemEvents] ([QueueDefinitionId]);
ALTER TABLE [dbo].[QueueItems] ADD CONSTRAINT [PK_dbo.QueueItems] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_ReviewerUserId] ON [dbo].[QueueItems] ([ReviewerUserId]);
CREATE NONCLUSTERED INDEX [IX_QueueItems_AncestorId] ON [dbo].[QueueItems] ([AncestorId], [IsDeleted]) WHERE ([AncestorId] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_OData_EndProcessing] ON [dbo].[QueueItems] ([EndProcessing], [TenantId], [QueueDefinitionId], [Status], [ReviewStatus], [ProcessingExceptionType], [Priority], [RobotId]);
CREATE NONCLUSTERED INDEX [IX_OData_StartProcessing] ON [dbo].[QueueItems] ([StartProcessing], [TenantId], [QueueDefinitionId], [Status], [ReviewStatus], [ProcessingExceptionType], [Priority], [RobotId]);
CREATE NONCLUSTERED INDEX [IX_QueueDefinitionId_EndProcessing_DueDate] ON [dbo].[QueueItems] ([QueueDefinitionId], [EndProcessing], [DueDate]);
CREATE NONCLUSTERED INDEX [IX_OData_Reference] ON [dbo].[QueueItems] ([QueueDefinitionId], [Reference]);
CREATE NONCLUSTERED INDEX [IX_QueueItems_GetNextItemByReference] ON [dbo].[QueueItems] ([QueueDefinitionId], [Reference], [Status], [HasDueDate] DESC, [Priority], [DueDate], [DeferDate], [Id]) INCLUDE ([RobotId], [StartProcessing]);
CREATE NONCLUSTERED INDEX [IX_Reports] ON [dbo].[QueueItems] ([IsDeleted], [QueueDefinitionId], [EndProcessing]) INCLUDE ([StartProcessing], [Status], [AncestorId], [ProcessingExceptionType]);
CREATE NONCLUSTERED INDEX [IX_QueueItems_GetNextItem] ON [dbo].[QueueItems] ([QueueDefinitionId], [Status], [HasDueDate] DESC, [Priority], [DueDate], [Id]) INCLUDE ([DeferDate], [RobotId], [StartProcessing], [RiskSlaDate]);
CREATE NONCLUSTERED INDEX [IX_Status_TenantId_DeferDate_DueDate_HasDueDate] ON [dbo].[QueueItems] ([Status], [TenantId], [DeferDate], [DueDate], [HasDueDate]) INCLUDE ([Priority], [QueueDefinitionId]);
CREATE NONCLUSTERED INDEX [IX_TenantId_INCLUDES] ON [dbo].[QueueItems] ([TenantId]) INCLUDE ([QueueDefinitionId], [Status], [CreationTime], [EndProcessing], [ProcessingExceptionType]);
CREATE NONCLUSTERED INDEX [IX_TenantId_Status_QueueDefinitionId] ON [dbo].[QueueItems] ([TenantId], [Status], [QueueDefinitionId], [IsDeleted]);
CREATE NONCLUSTERED INDEX [IX_QueueItems_RobotId] ON [dbo].[QueueItems] ([RobotId]);
CREATE NONCLUSTERED INDEX [IX_Key_TenantId] ON [dbo].[QueueItems] ([Key], [TenantId]);
CREATE NONCLUSTERED INDEX [IX_QueueDefinitionId_TenantId] ON [dbo].[QueueItems] ([QueueDefinitionId], [TenantId]) INCLUDE ([IsDeleted]);
CREATE NONCLUSTERED INDEX [IX_TenantId_QueueDefinitionId_Status] ON [dbo].[QueueItems] ([TenantId], [QueueDefinitionId], [Status]) INCLUDE ([IsDeleted], [CreationTime], [StartProcessing], [EndProcessing], [ProcessingExceptionType], [RobotId], [CreatorJobId], [ExecutorJobId], [DueDate], [DeferDate], [AncestorId], [Reference], [Priority], [LastModificationTime]);
ALTER TABLE [dbo].[QueueItemUniqueReferences] ADD CONSTRAINT [PK_dbo.QueueItemUniqueReferences] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_TenantId_QueueDefinitionId_Reference] ON [dbo].[QueueItemUniqueReferences] ([TenantId], [QueueDefinitionId], [Reference]);
ALTER TABLE [dbo].[QueueOrganizationUnits] ADD CONSTRAINT [PK_dbo.QueueOrganizationUnits] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_QueueOrganizationUnit] ON [dbo].[QueueOrganizationUnits] ([QueueDefinitionId], [OrganizationUnitId], [DeletionTime]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_QueueOrganizationUnits_TenantId_DeletionTime_OrganizationUnitId_QueueName] ON [dbo].[QueueOrganizationUnits] ([TenantId], [DeletionTime], [OrganizationUnitId], [QueueName]) INCLUDE ([QueueDefinitionId]);
CREATE NONCLUSTERED INDEX [IX_QueueOrganizationUnits_TenantId_IsDeleted_OrganizationUnitId] ON [dbo].[QueueOrganizationUnits] ([TenantId], [IsDeleted], [OrganizationUnitId]) INCLUDE ([QueueDefinitionId], [QueueName]);
CREATE NONCLUSTERED INDEX [IX_OrganizationUnitId] ON [dbo].[QueueOrganizationUnits] ([OrganizationUnitId]);
ALTER TABLE [dbo].[Releases] ADD CONSTRAINT [PK_dbo.Releases] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_EnvironmentId] ON [dbo].[Releases] ([EnvironmentId]);
CREATE NONCLUSTERED INDEX [IX_Releases_TenantId_IsDeleted] ON [dbo].[Releases] ([TenantId], [OrganizationUnitId], [IsDeleted]) INCLUDE ([Name], [EnvironmentId], [SupportsMultipleEntryPoints], [ProcessType]);
CREATE NONCLUSTERED INDEX [IX_Releases_Key] ON [dbo].[Releases] ([Key]);
CREATE NONCLUSTERED INDEX [IX_FeedId] ON [dbo].[Releases] ([FeedId]);
CREATE NONCLUSTERED INDEX [IX_EntryPointId] ON [dbo].[Releases] ([EntryPointId]);
ALTER TABLE [dbo].[ReleaseVersions] ADD CONSTRAINT [PK_dbo.ReleaseVersions] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_ReleaseId] ON [dbo].[ReleaseVersions] ([ReleaseId], [IsDeleted]) INCLUDE ([VersionNumber]);
CREATE NONCLUSTERED INDEX [IX_ReleaseId_CreationTime] ON [dbo].[ReleaseVersions] ([ReleaseId], [CreationTime] DESC) INCLUDE ([VersionNumber]) WHERE ([IsDeleted]=(0));
ALTER TABLE [dbo].[Robots] ADD CONSTRAINT [PK_dbo.Robots] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Key] ON [dbo].[Robots] ([Key], [DeletionTime]);
CREATE NONCLUSTERED INDEX [IX_MachineId] ON [dbo].[Robots] ([MachineId]);
CREATE NONCLUSTERED INDEX [IX_UserId] ON [dbo].[Robots] ([UserId]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_Robots_Name_TenantId] ON [dbo].[Robots] ([Name], [TenantId]) WHERE ([IsDeleted]=(0) AND [OrganizationUnitId] IS NULL);
CREATE UNIQUE NONCLUSTERED INDEX [UX_Robots_Name_TenantId_OrganizationUnitId] ON [dbo].[Robots] ([Name], [TenantId], [OrganizationUnitId]) WHERE ([IsDeleted]=(0) AND [OrganizationUnitId] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_Robots_IsDeleted_TenantId] ON [dbo].[Robots] ([IsDeleted], [TenantId]) INCLUDE ([OrganizationUnitId], [MachineId]);
CREATE NONCLUSTERED INDEX [IX_NormalizedUserName] ON [dbo].[Robots] ([TenantId], [IsDeleted], [HostingType], [NormalizedUserName]) INCLUDE ([Enabled], [ProvisionType], [Type]);
ALTER TABLE [dbo].[Roles] ADD CONSTRAINT [PK_dbo.Roles] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_DeleterUserId] ON [dbo].[Roles] ([DeleterUserId]);
CREATE NONCLUSTERED INDEX [IX_LastModifierUserId] ON [dbo].[Roles] ([LastModifierUserId]);
CREATE NONCLUSTERED INDEX [IX_CreatorUserId] ON [dbo].[Roles] ([CreatorUserId]);
CREATE NONCLUSTERED INDEX [IX_IsDeleted_TenantId_Name] ON [dbo].[Roles] ([IsDeleted], [TenantId], [Name]);
CREATE NONCLUSTERED INDEX [IX_TenantId_Name] ON [dbo].[Roles] ([TenantId], [Name]);
ALTER TABLE [dbo].[Tags] ADD CONSTRAINT [PK_dbo.Tags] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_TenantId_Name_Value_DeletionTime] ON [dbo].[Tags] ([TenantId], [Name], [Value], [DeletionTime]);
CREATE NONCLUSTERED INDEX [IX_TenantId_IsDeleted] ON [dbo].[Tags] ([TenantId], [IsDeleted]);
CREATE NONCLUSTERED INDEX [IX_TenantId] ON [dbo].[Tags] ([TenantId]);
ALTER TABLE [dbo].[Tenants] ADD CONSTRAINT [PK_dbo.Tenants] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_IsDeleted_TenancyName] ON [dbo].[Tenants] ([IsDeleted], [TenancyName]) INCLUDE ([DeletionTime], [Key]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_UniqueTenancyName] ON [dbo].[Tenants] ([TenancyName], [DeletionTime]);
CREATE NONCLUSTERED INDEX [IX_DeleterUserId] ON [dbo].[Tenants] ([DeleterUserId]);
CREATE NONCLUSTERED INDEX [IX_LastModifierUserId] ON [dbo].[Tenants] ([LastModifierUserId]);
CREATE NONCLUSTERED INDEX [IX_CreatorUserId] ON [dbo].[Tenants] ([CreatorUserId]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_Tenants_Key] ON [dbo].[Tenants] ([Key], [DeletionTime]);
ALTER TABLE [dbo].[UserOrganizationUnits] ADD CONSTRAINT [PK_dbo.UserOrganizationUnits] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_UserId] ON [dbo].[UserOrganizationUnits] ([UserId]);
CREATE NONCLUSTERED INDEX [IX_OrganizationUnitId] ON [dbo].[UserOrganizationUnits] ([OrganizationUnitId]);
CREATE NONCLUSTERED INDEX [IX_TenantId_RoleId] ON [dbo].[UserOrganizationUnits] ([TenantId], [IsDeleted], [RoleId]) INCLUDE ([OrganizationUnitId], [UserId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_OrganizationUnitId_UserId_RoleId_DeletionTime] ON [dbo].[UserOrganizationUnits] ([OrganizationUnitId], [UserId], [RoleId], [DeletionTime]);
CREATE NONCLUSTERED INDEX [IX_TenantId_OrganizationUnitId] ON [dbo].[UserOrganizationUnits] ([TenantId], [OrganizationUnitId]);
CREATE NONCLUSTERED INDEX [IX_TenantId_UserId] ON [dbo].[UserOrganizationUnits] ([TenantId], [IsDeleted], [UserId]) INCLUDE ([OrganizationUnitId], [RoleId]);
CREATE NONCLUSTERED INDEX [IX_TenantId_OrganizationUnitId_IsDeleted] ON [dbo].[UserOrganizationUnits] ([TenantId], [OrganizationUnitId], [IsDeleted], [UserId]) INCLUDE ([RoleId]);
ALTER TABLE [dbo].[UserRoles] ADD CONSTRAINT [PK_dbo.UserRoles] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_TenantId_RoleId] ON [dbo].[UserRoles] ([TenantId], [RoleId]);
CREATE NONCLUSTERED INDEX [IX_UserId_RoleId] ON [dbo].[UserRoles] ([UserId], [RoleId]);
CREATE NONCLUSTERED INDEX [IX_RoleId] ON [dbo].[UserRoles] ([RoleId]) INCLUDE ([UserId]);
ALTER TABLE [dbo].[Users] ADD CONSTRAINT [PK_dbo.Users] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Key] ON [dbo].[Users] ([Key], [TenantId], [DeletionTime]);
CREATE NONCLUSTERED INDEX [IX_DeleterUserId] ON [dbo].[Users] ([DeleterUserId]);
CREATE NONCLUSTERED INDEX [IX_LastModifierUserId] ON [dbo].[Users] ([LastModifierUserId]);
CREATE NONCLUSTERED INDEX [IX_CreatorUserId] ON [dbo].[Users] ([CreatorUserId]);
CREATE NONCLUSTERED INDEX [IX_IsDeleted_TenantId_EmailAddress] ON [dbo].[Users] ([IsDeleted], [TenantId], [EmailAddress]);
CREATE NONCLUSTERED INDEX [IX_IsDeleted_TenantId_UserName] ON [dbo].[Users] ([IsDeleted], [TenantId], [UserName]);
CREATE NONCLUSTERED INDEX [IX_TenantId_EmailAddress] ON [dbo].[Users] ([TenantId], [EmailAddress]);
CREATE NONCLUSTERED INDEX [IX_TenantId_UserName] ON [dbo].[Users] ([TenantId], [UserName]);
CREATE NONCLUSTERED INDEX [IX_TenantId_IsDeleted_Type] ON [dbo].[Users] ([TenantId], [IsDeleted], [Type]) INCLUDE ([Key]);
CREATE NONCLUSTERED INDEX [IX_IsDeleted_TenantId_NormalizedUserName] ON [dbo].[Users] ([IsDeleted], [TenantId], [NormalizedUserName]);
CREATE NONCLUSTERED INDEX [IX_TenantId_IsDeleted_NormalizedEmailAddress] ON [dbo].[Users] ([TenantId], [IsDeleted], [NormalizedEmailAddress]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_ExternalClientId] ON [dbo].[Users] ([TenantId], [ExternalClientId], [DeletionTime]) INCLUDE ([Key], [IsDeleted]) WHERE ([ExternalClientId] IS NOT NULL);
ALTER TABLE [dbo].[WebhookEvents] ADD CONSTRAINT [PK_dbo.WebhookEvents] PRIMARY KEY CLUSTERED ([Id], [WebhookId]);
CREATE UNIQUE NONCLUSTERED INDEX [UQ_Webhook_EventType] ON [dbo].[WebhookEvents] ([WebhookId], [EventType]);
ALTER TABLE [dbo].[Webhooks] ADD CONSTRAINT [PK_dbo.Webhooks] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_Tenant] ON [dbo].[Webhooks] ([TenantId], [IsDeleted]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_TenantId_Name_DeletionTime] ON [dbo].[Webhooks] ([TenantId], [Name], [DeletionTime]);
CREATE UNIQUE NONCLUSTERED INDEX [UX_Key] ON [dbo].[Webhooks] ([Key]);
ALTER TABLE [identity].[ApiResources] ADD CONSTRAINT [PK_ApiResources] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ApiResources_Name] ON [identity].[ApiResources] ([Name]);
ALTER TABLE [identity].[ApiResourceScopes] ADD CONSTRAINT [PK_ApiResourceScopes] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ApiResourceScopes_ApiResourceId_Scope] ON [identity].[ApiResourceScopes] ([ApiResourceId], [Scope]);
ALTER TABLE [identity].[ApiResourceSecrets] ADD CONSTRAINT [PK_ApiResourceSecrets] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_ApiResourceSecrets_ApiResourceId] ON [identity].[ApiResourceSecrets] ([ApiResourceId]);
ALTER TABLE [identity].[ApiScopes] ADD CONSTRAINT [PK_ApiScopes] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_ApiScopes_ApiResourceId] ON [identity].[ApiScopes] ([ApiResourceId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ApiScopes_Name] ON [identity].[ApiScopes] ([Name]);
ALTER TABLE [identity].[AspNetUsers] ADD CONSTRAINT [PK_AspNetUsers] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_AspNetUsers_MasterPartitionId] ON [identity].[AspNetUsers] ([MasterPartitionId]);
CREATE NONCLUSTERED INDEX [EmailIndex] ON [identity].[AspNetUsers] ([NormalizedEmail]);
CREATE NONCLUSTERED INDEX [UserNameIndex] ON [identity].[AspNetUsers] ([NormalizedUserName], [IsDeleted]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_MasterPartitionId_DirectoryId] ON [identity].[AspNetUsers] ([MasterPartitionId], [DirectoryId], [DeletionTime]) WHERE ([DirectoryId] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_MasterPartitionId_DirectoryId_DirectoryGroup] ON [identity].[AspNetUsers] ([MasterPartitionId], [DirectoryId]) WHERE ([DirectoryId] IS NOT NULL AND [Type]=(3) AND [IsDeleted]=(0));
ALTER TABLE [identity].[ClientClaims] ADD CONSTRAINT [PK_ClientClaims] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ClientClaims_ClientId_Type_Value] ON [identity].[ClientClaims] ([ClientId], [Type], [Value]);
ALTER TABLE [identity].[ClientDetails] ADD CONSTRAINT [PK_ClientDetails] PRIMARY KEY CLUSTERED ([ClientId], [PartitionId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ClientDetails_ClientId] ON [identity].[ClientDetails] ([ClientId]) WHERE ([IsDeleted]=(0));
CREATE NONCLUSTERED INDEX [IX_ClientDetails_PartitionId] ON [identity].[ClientDetails] ([PartitionId]) WHERE ([IsDeleted]=(0));
ALTER TABLE [identity].[ClientGrantTypes] ADD CONSTRAINT [PK_ClientGrantTypes] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ClientGrantTypes_ClientId_GrantType] ON [identity].[ClientGrantTypes] ([ClientId], [GrantType]);
ALTER TABLE [identity].[ClientPostLogoutRedirectUris] ADD CONSTRAINT [PK_ClientPostLogoutRedirectUris] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ClientPostLogoutRedirectUris_ClientId_PostLogoutRedirectUri] ON [identity].[ClientPostLogoutRedirectUris] ([ClientId], [PostLogoutRedirectUri]);
ALTER TABLE [identity].[ClientRedirectUris] ADD CONSTRAINT [PK_ClientRedirectUris] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ClientRedirectUris_ClientId_RedirectUri] ON [identity].[ClientRedirectUris] ([ClientId], [RedirectUri]);
ALTER TABLE [identity].[Clients] ADD CONSTRAINT [PK_Clients] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Clients_ClientId] ON [identity].[Clients] ([ClientId]);
CREATE NONCLUSTERED INDEX [IX_Clients_ClientName] ON [identity].[Clients] ([ClientName]);
ALTER TABLE [identity].[ClientScopes] ADD CONSTRAINT [PK_ClientScopes] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ClientScopes_ClientId_Scope] ON [identity].[ClientScopes] ([ClientId], [Scope]);
ALTER TABLE [identity].[ClientSecrets] ADD CONSTRAINT [PK_ClientSecrets] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_ClientSecrets_ClientId_Value] ON [identity].[ClientSecrets] ([ClientId], [Value]) INCLUDE ([Created], [Description], [Expiration], [Type]);
ALTER TABLE [identity].[Groups] ADD CONSTRAINT [PK_Groups] PRIMARY KEY CLUSTERED ([PartitionId], [Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Groups_PartitionId_Name] ON [identity].[Groups] ([PartitionId], [Name]) WHERE ([IsDeleted]=(0));
ALTER TABLE [identity].[IdentityResources] ADD CONSTRAINT [PK_IdentityResources] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_IdentityResources_Name] ON [identity].[IdentityResources] ([Name]);
ALTER TABLE [identity].[Partitions] ADD CONSTRAINT [PK_Partitions] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Partitions_GlobalId] ON [identity].[Partitions] ([GlobalId]);
ALTER TABLE [identity].[UserGroups] ADD CONSTRAINT [PK_UserGroups] PRIMARY KEY CLUSTERED ([PartitionId], [UserId], [GroupId]);
CREATE NONCLUSTERED INDEX [IX_UserGroups_PartitionId_GroupId] ON [identity].[UserGroups] ([PartitionId], [GroupId]);
CREATE NONCLUSTERED INDEX [IX_UserGroups_UserId_PartitionId] ON [identity].[UserGroups] ([UserId], [PartitionId]);
ALTER TABLE [identity].[UserPartitions] ADD CONSTRAINT [PK_UserPartitions] PRIMARY KEY CLUSTERED ([UserId], [PartitionId]);
CREATE NONCLUSTERED INDEX [IX_UserPartitions_PartitionId] ON [identity].[UserPartitions] ([PartitionId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_UserPartitions_UserId] ON [identity].[UserPartitions] ([UserId]);
ALTER TABLE [resx].[Entities] ADD CONSTRAINT [PK_Entities] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_Entities_AccountKey_TenantKey_SearchState_Scope] ON [resx].[Entities] ([AccountKey], [TenantKey], [SearchState], [Scope]) INCLUDE ([EntityType], [DisplayName], [Source]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Entities_EntityKey] ON [resx].[Entities] ([EntityKey]);
ALTER TABLE [resx].[EntityDependencies] ADD CONSTRAINT [PK_EntityDependencies] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_EntityDependencies_DependsOnId] ON [resx].[EntityDependencies] ([DependsOnId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_EntityDependencies_EntityId_DependsOnId_AccountKey_TenantKey] ON [resx].[EntityDependencies] ([EntityId], [DependsOnId], [AccountKey], [TenantKey]) WHERE ([TenantKey] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_EntityDependencies_AccountKey_TenantKey] ON [resx].[EntityDependencies] ([AccountKey], [TenantKey]);
ALTER TABLE [resx].[EntityFolders] ADD CONSTRAINT [PK_EntityFolders] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_EntityFolders_AccountKey_TenantKey] ON [resx].[EntityFolders] ([AccountKey], [TenantKey]);
CREATE NONCLUSTERED INDEX [IX_EntityFolders_EntityId] ON [resx].[EntityFolders] ([EntityId]) INCLUDE ([FolderId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_EntityFolders_EntityId_FolderId] ON [resx].[EntityFolders] ([EntityId], [FolderId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_EntityFolders_EntityKey_FolderKey] ON [resx].[EntityFolders] ([EntityKey], [FolderKey]) WHERE ([EntityKey] IS NOT NULL AND [FolderKey] IS NOT NULL);
CREATE NONCLUSTERED INDEX [IX_EntityFolders_FolderId] ON [resx].[EntityFolders] ([FolderId]) INCLUDE ([EntityId]);
CREATE NONCLUSTERED INDEX [IX_EntityFolders_EntityKey] ON [resx].[EntityFolders] ([EntityKey]) INCLUDE ([FolderId]);
CREATE NONCLUSTERED INDEX [IX_EntityFolders_FolderKey] ON [resx].[EntityFolders] ([FolderKey]) INCLUDE ([EntityId]);
ALTER TABLE [resx].[EntityTags] ADD CONSTRAINT [PK_EntityTags] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_EntityTags_AccountKey_TenantKey] ON [resx].[EntityTags] ([AccountKey], [TenantKey]);
CREATE NONCLUSTERED INDEX [IX_EntityTags_EntityId] ON [resx].[EntityTags] ([EntityId]) INCLUDE ([TagId]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_EntityTags_EntityId_TagId] ON [resx].[EntityTags] ([EntityId], [TagId]);
CREATE NONCLUSTERED INDEX [IX_EntityTags_TagId] ON [resx].[EntityTags] ([TagId]) INCLUDE ([EntityId]);
ALTER TABLE [resx].[Folders] ADD CONSTRAINT [PK_Folders] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Folders_AccountKey_TenantKey_Code] ON [resx].[Folders] ([AccountKey], [TenantKey], [Code]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Folders_Key] ON [resx].[Folders] ([Key]);
ALTER TABLE [resx].[Ledger] ADD CONSTRAINT [PK_Ledger] PRIMARY KEY CLUSTERED ([LedgerId]);
CREATE NONCLUSTERED INDEX [X_Unique_NonClusteredIndex_EntityId] ON [resx].[Ledger] ([EntityId]);
CREATE NONCLUSTERED INDEX [IX_Unique_NonClusteredIndex_EntityName] ON [resx].[Ledger] ([EntityName]);
CREATE NONCLUSTERED INDEX [IX_NonClusteredIndex_LedgerId_EntityName] ON [resx].[Ledger] ([LedgerId], [EntityName]);
ALTER TABLE [resx].[TagLabels] ADD CONSTRAINT [PK_TagLabels] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_TagLabels_AccountKey_TenantKey_Type_NormalizedName] ON [resx].[TagLabels] ([AccountKey], [TenantKey], [Type], [NormalizedName]);
CREATE NONCLUSTERED INDEX [IX_TagLabels_Key] ON [resx].[TagLabels] ([Key]);
ALTER TABLE [resx].[Tags] ADD CONSTRAINT [PK_Tags] PRIMARY KEY CLUSTERED ([Id]);
CREATE UNIQUE NONCLUSTERED INDEX [IX_Tags_AccountKey_TenantKey_NormalizedName_NormalizedValue] ON [resx].[Tags] ([AccountKey], [TenantKey], [NormalizedName], [NormalizedValue]);
ALTER TABLE [resx].[TagValues] ADD CONSTRAINT [PK_TagValues] PRIMARY KEY CLUSTERED ([Id]);
CREATE NONCLUSTERED INDEX [IX_TagValues_Key] ON [resx].[TagValues] ([Key]);
CREATE NONCLUSTERED INDEX [IX_TagValues_TagLabelId_AccountKey_TenantKey_NormalizedValue] ON [resx].[TagValues] ([TagLabelId], [AccountKey], [TenantKey], [NormalizedValue]);
CREATE NONCLUSTERED INDEX [IX_TagValues_AccountKey_TenantKey] ON [resx].[TagValues] ([AccountKey], [TenantKey]);
ALTER TABLE [dbo].[Tags] ADD CONSTRAINT [Check_NotEmpty] CHECK (len([Name])>(0));
ALTER TABLE [identity].[AspNetUsers] ADD CONSTRAINT [CK_RobotDirectoryIdNull] CHECK ([Type]<>(1) OR [DirectoryId] IS NULL);
GO

ALTER TABLE [dbo].[AssetOrganizationUnits] ADD CONSTRAINT [FK_dbo.AssetOrganizationUnits_dbo.Assets_AssetId] FOREIGN KEY ([AssetId]) REFERENCES [dbo].[Assets] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[AssetOrganizationUnits] ADD CONSTRAINT [FK_dbo.AssetOrganizationUnits_dbo.OrganizationUnits_OrganizationUnitId] FOREIGN KEY ([OrganizationUnitId]) REFERENCES [dbo].[OrganizationUnits] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[AssetTags] ADD CONSTRAINT [FK_dbo.AssetTags_dbo.Assets_AssetId] FOREIGN KEY ([AssetId]) REFERENCES [dbo].[Assets] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[AssetTags] ADD CONSTRAINT [FK_dbo.AssetTags_dbo.Tags_TagId] FOREIGN KEY ([TagId]) REFERENCES [dbo].[Tags] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[AssetValues] ADD CONSTRAINT [FK_dbo.AssetValues_dbo.Assets_AssetId] FOREIGN KEY ([AssetId]) REFERENCES [dbo].[Assets] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[AssetValues] ADD CONSTRAINT [FK_dbo.AssetValues_dbo.Releases_ReleaseId] FOREIGN KEY ([ReleaseId]) REFERENCES [dbo].[Releases] ([Id]);
ALTER TABLE [dbo].[AssetValues] ADD CONSTRAINT [FK_dbo.AssetValues_dbo.Robots_RobotId] FOREIGN KEY ([RobotId]) REFERENCES [dbo].[Robots] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[AssetValues] ADD CONSTRAINT [FK_dbo.AssetValues_dbo.Users_UserId] FOREIGN KEY ([UserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[JobEvents] ADD CONSTRAINT [FK_dbo.JobEvents_dbo.Jobs_JobId] FOREIGN KEY ([JobId]) REFERENCES [dbo].[Jobs] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[JobEvents] ADD CONSTRAINT [FK_dbo.JobEvents_dbo.Users_CreatorUserId] FOREIGN KEY ([CreatorUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Jobs] ADD CONSTRAINT [FK_dbo.Jobs_dbo.ProcessSchedules_StartingScheduleId] FOREIGN KEY ([StartingScheduleId]) REFERENCES [dbo].[ProcessSchedules] ([Id]);
ALTER TABLE [dbo].[Jobs] ADD CONSTRAINT [FK_dbo.Jobs_dbo.Releases_ReleaseId] FOREIGN KEY ([ReleaseId]) REFERENCES [dbo].[Releases] ([Id]);
ALTER TABLE [dbo].[Jobs] ADD CONSTRAINT [FK_dbo.Jobs_dbo.ReleaseVersions_ReleaseVersionId] FOREIGN KEY ([ReleaseVersionId]) REFERENCES [dbo].[ReleaseVersions] ([Id]);
ALTER TABLE [dbo].[Jobs] ADD CONSTRAINT [FK_dbo.Jobs_dbo.Robots_RobotId] FOREIGN KEY ([RobotId]) REFERENCES [dbo].[Robots] ([Id]);
ALTER TABLE [dbo].[OrganizationUnits] ADD CONSTRAINT [FK_dbo.AbpOrganizationUnits_dbo.AbpOrganizationUnits_ParentId] FOREIGN KEY ([ParentId]) REFERENCES [dbo].[OrganizationUnits] ([Id]);
ALTER TABLE [dbo].[OrganizationUnits] ADD CONSTRAINT [FK_dbo.OrganizationUnits_dbo.Users_OwnerId] FOREIGN KEY ([OwnerId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Permissions] ADD CONSTRAINT [FK_dbo.AbpPermissions_dbo.AbpRoles_RoleId] FOREIGN KEY ([RoleId]) REFERENCES [dbo].[Roles] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[ProcessSchedules] ADD CONSTRAINT [FK_dbo.ProcessSchedules_dbo.QueueDefinitions_QueueDefinitionId] FOREIGN KEY ([QueueDefinitionId]) REFERENCES [dbo].[QueueDefinitions] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[ProcessSchedules] ADD CONSTRAINT [FK_dbo.ProcessSchedules_dbo.Releases_ReleaseId] FOREIGN KEY ([ReleaseId]) REFERENCES [dbo].[Releases] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[QueueDefinitions] ADD CONSTRAINT [FK_dbo.QueueDefinitions_dbo.Releases_ReleaseId] FOREIGN KEY ([ReleaseId]) REFERENCES [dbo].[Releases] ([Id]);
ALTER TABLE [dbo].[QueueDefinitionTags] ADD CONSTRAINT [FK_dbo.QueueDefinitionTags_dbo.QueueDefinitions_QueueDefinitionId] FOREIGN KEY ([QueueDefinitionId]) REFERENCES [dbo].[QueueDefinitions] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[QueueDefinitionTags] ADD CONSTRAINT [FK_dbo.QueueDefinitionTags_dbo.Tags_TagId] FOREIGN KEY ([TagId]) REFERENCES [dbo].[Tags] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[QueueItemEvents] ADD CONSTRAINT [FK_dbo.QueueItemEvents_dbo.QueueItems_QueueItemId] FOREIGN KEY ([QueueItemId]) REFERENCES [dbo].[QueueItems] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[QueueItemEvents] ADD CONSTRAINT [FK_dbo.QueueItemEvents_dbo.Users_ReviewerUserId] FOREIGN KEY ([ReviewerUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[QueueItemEvents] ADD CONSTRAINT [FK_dbo.QueueItemEvents_dbo.Users_UserId] FOREIGN KEY ([UserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[QueueItems] ADD CONSTRAINT [FK_dbo.QueueItems_dbo.QueueDefinitions_QueueDefinitionId] FOREIGN KEY ([QueueDefinitionId]) REFERENCES [dbo].[QueueDefinitions] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[QueueItems] ADD CONSTRAINT [FK_dbo.QueueItems_dbo.Robots_RobotId] FOREIGN KEY ([RobotId]) REFERENCES [dbo].[Robots] ([Id]);
ALTER TABLE [dbo].[QueueItems] ADD CONSTRAINT [FK_dbo.QueueItems_dbo.Users_ReviewerUserId] FOREIGN KEY ([ReviewerUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[QueueOrganizationUnits] ADD CONSTRAINT [FK_dbo.QueueOrganizationUnits_dbo.OrganizationUnits_OrganizationUnitId] FOREIGN KEY ([OrganizationUnitId]) REFERENCES [dbo].[OrganizationUnits] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[QueueOrganizationUnits] ADD CONSTRAINT [FK_dbo.QueueOrganizationUnits_dbo.QueueDefinitions_QueueDefinitionId] FOREIGN KEY ([QueueDefinitionId]) REFERENCES [dbo].[QueueDefinitions] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[Releases] ADD CONSTRAINT [FK_Releases_PackageEntryPoints] FOREIGN KEY ([EntryPointId]) REFERENCES [dbo].[PackageEntryPoints] ([Id]) ON DELETE SET NULL;
ALTER TABLE [dbo].[ReleaseVersions] ADD CONSTRAINT [FK_dbo.ReleaseVersions_dbo.Releases_ReleaseId] FOREIGN KEY ([ReleaseId]) REFERENCES [dbo].[Releases] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[Robots] ADD CONSTRAINT [FK_dbo.Robots_dbo.Users_UserId] FOREIGN KEY ([UserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Roles] ADD CONSTRAINT [FK_dbo.AbpRoles_dbo.AbpUsers_CreatorUserId] FOREIGN KEY ([CreatorUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Roles] ADD CONSTRAINT [FK_dbo.AbpRoles_dbo.AbpUsers_DeleterUserId] FOREIGN KEY ([DeleterUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Roles] ADD CONSTRAINT [FK_dbo.AbpRoles_dbo.AbpUsers_LastModifierUserId] FOREIGN KEY ([LastModifierUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Tags] ADD CONSTRAINT [FK_dbo.Tags_dbo.Tenants_TenantId] FOREIGN KEY ([TenantId]) REFERENCES [dbo].[Tenants] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[Tenants] ADD CONSTRAINT [FK_dbo.AbpTenants_dbo.AbpUsers_CreatorUserId] FOREIGN KEY ([CreatorUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Tenants] ADD CONSTRAINT [FK_dbo.AbpTenants_dbo.AbpUsers_DeleterUserId] FOREIGN KEY ([DeleterUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Tenants] ADD CONSTRAINT [FK_dbo.AbpTenants_dbo.AbpUsers_LastModifierUserId] FOREIGN KEY ([LastModifierUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[UserOrganizationUnits] ADD CONSTRAINT [FK_dbo.UserOrganizationUnits_dbo.OrganizationUnits_OrganizationUnitId] FOREIGN KEY ([OrganizationUnitId]) REFERENCES [dbo].[OrganizationUnits] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[UserOrganizationUnits] ADD CONSTRAINT [FK_dbo.UserOrganizationUnits_dbo.Roles_RoleId] FOREIGN KEY ([RoleId]) REFERENCES [dbo].[Roles] ([Id]);
ALTER TABLE [dbo].[UserOrganizationUnits] ADD CONSTRAINT [FK_dbo.UserOrganizationUnits_dbo.Users_UserId] FOREIGN KEY ([UserId]) REFERENCES [dbo].[Users] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[UserRoles] ADD CONSTRAINT [FK_dbo.AbpUserRoles_dbo.AbpUsers_UserId] FOREIGN KEY ([UserId]) REFERENCES [dbo].[Users] ([Id]) ON DELETE CASCADE;
ALTER TABLE [dbo].[Users] ADD CONSTRAINT [FK_dbo.AbpUsers_dbo.AbpUsers_CreatorUserId] FOREIGN KEY ([CreatorUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Users] ADD CONSTRAINT [FK_dbo.AbpUsers_dbo.AbpUsers_DeleterUserId] FOREIGN KEY ([DeleterUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[Users] ADD CONSTRAINT [FK_dbo.AbpUsers_dbo.AbpUsers_LastModifierUserId] FOREIGN KEY ([LastModifierUserId]) REFERENCES [dbo].[Users] ([Id]);
ALTER TABLE [dbo].[WebhookEvents] ADD CONSTRAINT [FK_dbo.WebhookEvents_dbo.Webhooks_WebhookId] FOREIGN KEY ([WebhookId]) REFERENCES [dbo].[Webhooks] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ApiResourceScopes] ADD CONSTRAINT [FK_ApiResourceScopes_ApiResources_ApiResourceId] FOREIGN KEY ([ApiResourceId]) REFERENCES [identity].[ApiResources] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ApiResourceSecrets] ADD CONSTRAINT [FK_ApiResourceSecrets_ApiResources_ApiResourceId] FOREIGN KEY ([ApiResourceId]) REFERENCES [identity].[ApiResources] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[AspNetUsers] ADD CONSTRAINT [FK_AspNetUsers_Partitions_MasterPartitionId] FOREIGN KEY ([MasterPartitionId]) REFERENCES [identity].[Partitions] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ClientClaims] ADD CONSTRAINT [FK_ClientClaims_Clients_ClientId] FOREIGN KEY ([ClientId]) REFERENCES [identity].[Clients] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ClientDetails] ADD CONSTRAINT [FK_ClientDetails_Clients_ClientId] FOREIGN KEY ([ClientId]) REFERENCES [identity].[Clients] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ClientGrantTypes] ADD CONSTRAINT [FK_ClientGrantTypes_Clients_ClientId] FOREIGN KEY ([ClientId]) REFERENCES [identity].[Clients] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ClientPostLogoutRedirectUris] ADD CONSTRAINT [FK_ClientPostLogoutRedirectUris_Clients_ClientId] FOREIGN KEY ([ClientId]) REFERENCES [identity].[Clients] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ClientRedirectUris] ADD CONSTRAINT [FK_ClientRedirectUris_Clients_ClientId] FOREIGN KEY ([ClientId]) REFERENCES [identity].[Clients] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ClientScopes] ADD CONSTRAINT [FK_ClientScopes_Clients_ClientId] FOREIGN KEY ([ClientId]) REFERENCES [identity].[Clients] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[ClientSecrets] ADD CONSTRAINT [FK_ClientSecrets_Clients_ClientId] FOREIGN KEY ([ClientId]) REFERENCES [identity].[Clients] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[Groups] ADD CONSTRAINT [FK_Groups_Partitions_PartitionId] FOREIGN KEY ([PartitionId]) REFERENCES [identity].[Partitions] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[UserGroups] ADD CONSTRAINT [FK_UserGroups_AspNetUsers_UserId] FOREIGN KEY ([UserId]) REFERENCES [identity].[AspNetUsers] ([Id]) ON DELETE CASCADE;
ALTER TABLE [identity].[UserGroups] ADD CONSTRAINT [FK_UserGroups_Groups_PartitionId_GroupId] FOREIGN KEY ([PartitionId], [GroupId]) REFERENCES [identity].[Groups] ([PartitionId], [Id]);
ALTER TABLE [identity].[UserGroups] ADD CONSTRAINT [FK_UserGroups_UserPartitions_UserId_PartitionId] FOREIGN KEY ([UserId], [PartitionId]) REFERENCES [identity].[UserPartitions] ([UserId], [PartitionId]);
ALTER TABLE [identity].[UserPartitions] ADD CONSTRAINT [FK_UserPartitions_AspNetUsers_UserId] FOREIGN KEY ([UserId]) REFERENCES [identity].[AspNetUsers] ([Id]);
ALTER TABLE [identity].[UserPartitions] ADD CONSTRAINT [FK_UserPartitions_Partitions_PartitionId] FOREIGN KEY ([PartitionId]) REFERENCES [identity].[Partitions] ([Id]) ON DELETE CASCADE;
ALTER TABLE [resx].[EntityDependencies] ADD CONSTRAINT [FK_EntityDependencies_Entities_DependsOnId] FOREIGN KEY ([DependsOnId]) REFERENCES [resx].[Entities] ([Id]) ON DELETE CASCADE;
ALTER TABLE [resx].[EntityDependencies] ADD CONSTRAINT [FK_EntityDependencies_Entities_EntityId] FOREIGN KEY ([EntityId]) REFERENCES [resx].[Entities] ([Id]);
ALTER TABLE [resx].[EntityFolders] ADD CONSTRAINT [FK_EntityFolders_Entities_EntityId] FOREIGN KEY ([EntityId]) REFERENCES [resx].[Entities] ([Id]);
ALTER TABLE [resx].[EntityFolders] ADD CONSTRAINT [FK_EntityFolders_Folders_FolderId] FOREIGN KEY ([FolderId]) REFERENCES [resx].[Folders] ([Id]);
ALTER TABLE [resx].[EntityTags] ADD CONSTRAINT [FK_EntityTags_Entities_EntityId] FOREIGN KEY ([EntityId]) REFERENCES [resx].[Entities] ([Id]) ON DELETE CASCADE;
ALTER TABLE [resx].[EntityTags] ADD CONSTRAINT [FK_EntityTags_Tags_TagId] FOREIGN KEY ([TagId]) REFERENCES [resx].[Tags] ([Id]) ON DELETE CASCADE;
ALTER TABLE [resx].[TagValues] ADD CONSTRAINT [FK_TagValues_TagLabels_TagLabelId] FOREIGN KEY ([TagLabelId]) REFERENCES [resx].[TagLabels] ([Id]) ON DELETE CASCADE;
GO

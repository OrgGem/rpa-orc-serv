-- Requires the synthetic tenant and folder from orchestrator-core/tests/seed-23.4.sql.
IF DB_NAME() NOT LIKE N'Rust234Test[_]%' OR NOT EXISTS
   (SELECT 1 FROM sys.extended_properties WHERE class=0 AND name=N'RustPortTestOwner')
    THROW 50001, 'Expected a disposable Rust port test database.', 1;
SET XACT_ABORT ON;
SET QUOTED_IDENTIFIER ON;
SET ANSI_NULLS ON;
SET ANSI_WARNINGS ON;
SET ANSI_PADDING ON;
SET ARITHABORT ON;
SET CONCAT_NULL_YIELDS_NULL ON;
SET NUMERIC_ROUNDABORT OFF;
BEGIN TRANSACTION;
DECLARE @tenant int, @folder bigint, @queue bigint;
SELECT @tenant=t.Id,@folder=f.Id FROM dbo.Tenants t JOIN dbo.OrganizationUnits f ON f.TenantId=t.Id
WHERE t.[Key]=N'00000000-0000-4000-8000-000000000011' AND f.[Key]='00000000-0000-4000-8000-000000000021';
IF @folder IS NULL THROW 50001, 'The synthetic modern folder must already exist.', 1;
SELECT @queue=Id FROM dbo.QueueDefinitions WITH (UPDLOCK,HOLDLOCK)
WHERE TenantId=@tenant AND [Key]='00000000-0000-4000-8000-000000000041';
IF @queue IS NULL
BEGIN
    INSERT dbo.QueueDefinitions (TenantId,OrganizationUnitId,[Key],Name,Description,MaxNumberOfRetries,
        AcceptAutomaticallyRetry,EnforceUniqueReference,IsDeleted,CreationTime)
    VALUES (@tenant,@folder,'00000000-0000-4000-8000-000000000041',N'RustNativeQueue',
        N'Synthetic queue for native transaction tests',0,0,1,0,GETUTCDATE());
    SET @queue=CONVERT(bigint,SCOPE_IDENTITY());
END;
IF NOT EXISTS (SELECT 1 FROM dbo.QueueOrganizationUnits WHERE TenantId=@tenant
               AND OrganizationUnitId=@folder AND QueueDefinitionId=@queue AND IsDeleted=0)
    INSERT dbo.QueueOrganizationUnits (TenantId,OrganizationUnitId,QueueDefinitionId,QueueName,IsDeleted,CreationTime)
    VALUES (@tenant,@folder,@queue,N'RustNativeQueue',0,GETUTCDATE());
COMMIT TRANSACTION;

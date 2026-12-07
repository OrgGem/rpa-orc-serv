SET NOCOUNT ON;
BEGIN TRY
BEGIN TRANSACTION;
DECLARE @now datetime = GETUTCDATE();
IF EXISTS (
    SELECT 1 FROM dbo.QueueDefinitions WITH (UPDLOCK, HOLDLOCK)
    WHERE TenantId = @P1 AND Name = @P3 AND IsDeleted = 0
)
BEGIN
    ROLLBACK TRANSACTION;
    SELECT CAST(1 AS int) AS status, CAST(NULL AS bigint) AS id;
    RETURN;
END;
INSERT dbo.QueueDefinitions (
    TenantId, OrganizationUnitId, Name, Description,
    MaxNumberOfRetries, AcceptAutomaticallyRetry, EnforceUniqueReference,
    SpecificDataJsonSchema, OutputDataJsonSchema, AnalyticsDataJsonSchema,
    SlaInMinutes, RiskSlaInMinutes, [Key], Encrypted, IsDeleted, CreationTime
)
VALUES (
    @P1, @P2, @P3, @P4,
    @P5, @P6, @P7,
    @P8, @P9, @P10,
    @P11, @P12, NEWID(), 0, 0, @now
);
DECLARE @id bigint = CONVERT(bigint, SCOPE_IDENTITY());
INSERT dbo.QueueOrganizationUnits (
    TenantId, QueueName, QueueDefinitionId, OrganizationUnitId, IsDeleted, CreationTime
)
VALUES (@P1, @P3, @id, @P2, 0, @now);
COMMIT TRANSACTION;
SELECT CAST(0 AS int) AS status, @id AS id;
END TRY
BEGIN CATCH
    IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;
    THROW;
END CATCH;

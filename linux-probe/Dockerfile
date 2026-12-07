FROM python:3.11-slim-bullseye@sha256:9e25f400253a5fa3191813d6a67eb801ca1e6f012b3bd2588fa6920b59e3eba6 AS config-python
RUN rm -rf /usr/local/lib/python3.11/site-packages

FROM mcr.microsoft.com/dotnet/aspnet:6.0.36-bullseye-slim@sha256:aea501c911bdc8babe50f55f5aca89bcdd59fd89e72063d08c2ce29af1d76024 AS probe
WORKDIR /opt/uipath
COPY apps/ ./apps/
COPY --chmod=0555 start.sh /usr/local/bin/uipath-probe
COPY --chmod=0555 smoke.sh /usr/local/bin/uipath-smoke
COPY --chmod=0555 suite.sh /usr/local/bin/uipath-suite
RUN mkdir -p /var/lib/uipath && chown 65534:65534 /var/lib/uipath
ENV ASPNETCORE_URLS=http://0.0.0.0:8080 \
    DOTNET_EnableDiagnostics=0 \
    HOME=/tmp
USER 65534:65534
ENTRYPOINT ["/bin/sh", "/usr/local/bin/uipath-probe"]
CMD ["orchestrator"]

FROM probe AS lab
USER root
COPY --from=config-python /usr/local/bin/python3.11 /usr/local/bin/python3.11
COPY --from=config-python /usr/local/lib/libpython3.11.so.1.0 /usr/local/lib/
COPY --from=config-python /usr/local/lib/python3.11 /usr/local/lib/python3.11
RUN ldconfig && python3.11 -c "import json, xml.etree.ElementTree as ET; ET.fromstring('<configuration/>')" \
    && install -d -o 65534 -g 65534 -m 0700 /run/uipath-runtime \
    && ln -sf /run/uipath-runtime/orchestrator.config apps/orchestrator/UiPath.Orchestrator.dll.config \
    && for app in identity catalog webhooks; do ln -s "/run/uipath-runtime/$app.json" "apps/$app/appsettings.Production.json"; done
USER 65534:65534
COPY --chmod=0555 render-config.py /usr/local/bin/uipath-render-config
COPY --chmod=0555 issue-lab-cert.sh /usr/local/bin/uipath-issue-cert
COPY --chmod=0555 init-alb.py /usr/local/bin/uipath-init-alb
COPY --chmod=0444 forward.py /usr/local/lib/uipath-forward.py
COPY --chmod=0555 health.sh /usr/local/bin/uipath-health
EXPOSE 18443 18444
HEALTHCHECK --interval=30s --timeout=20s --start-period=90s --retries=3 CMD ["/usr/local/bin/uipath-health"]
CMD ["suite"]

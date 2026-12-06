FROM python:3.13-slim@sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg curl ca-certificates tzdata && rm -rf /var/lib/apt/lists/*
RUN apt-get update && apt-get install -y --no-install-recommends poppler-utils && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY backup.py server.py learning.py editorial.py source_check.py ./
COPY importer/ importer/
COPY redakcja/ redakcja/
COPY content/ content/
COPY web/ web/
ENV PRAWKO_HOST=0.0.0.0 PYTHONUNBUFFERED=1
EXPOSE 8765
CMD ["python", "server.py"]

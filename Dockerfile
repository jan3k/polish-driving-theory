FROM python:3.13-slim
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg curl ca-certificates tzdata && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY server.py learning.py editorial.py source_check.py ./
COPY importer/ importer/
COPY content/ content/
COPY web/ web/
ENV PRAWKO_HOST=0.0.0.0 PYTHONUNBUFFERED=1
EXPOSE 8765
CMD ["python", "server.py"]

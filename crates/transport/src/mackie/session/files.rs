//! File download/upload framing and completion operations.

use super::*;

impl MackieSession {
    // ---- file transfer ----

    /// Read the stored show using the vendor's readiness/completion handshake.
    /// No recall, store, or show upload is issued. Completion is sent on errors too.
    pub async fn download_show_archive_guarded(
        &self,
        timeout: Duration,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<Vec<u8>> {
        let _file_lane = tokio::time::timeout(timeout, self.file_lane.lock())
            .await
            .map_err(|_| anyhow::anyhow!("Show file lane busy"))?;
        let ready = self
            .send_request_guarded(
                Command::ShowSnapshot,
                6u32.to_be_bytes().to_vec(),
                Duration::from_secs(5),
                authorize,
            )
            .await?;
        anyhow::ensure!(
            ready.body.len() == 8
                && ready.body[..4] == 6u32.to_be_bytes()
                && ready.body[4..] == 1u32.to_be_bytes(),
            "Mixer show is not ready for archive read (readiness reply: {:02x?})",
            &ready.body[..ready.body.len().min(32)]
        );
        let result = tokio::time::timeout(
            timeout,
            self.download_file_locked("Show.zip", timeout, authorize),
        )
        .await;
        // Release this session's show-transfer handshake even when authority has
        // changed. This is completion of our read, never a mixer-state mutation.
        let completed = tokio::time::timeout(Duration::from_secs(2), self.show_ok()).await;
        let bytes = result.map_err(|_| anyhow::anyhow!("Show archive download timed out"))??;
        completed.map_err(|_| anyhow::anyhow!("Show read completion timed out"))??;
        Ok(bytes)
    }

    pub async fn download_file(
        &self,
        filename: &str,
        timeout: std::time::Duration,
    ) -> anyhow::Result<Vec<u8>> {
        validate_filename(filename)?;
        let _file_lane = self.file_lane.lock().await;
        self.download_file_locked(filename, timeout, &|| true).await
    }

    async fn download_file_locked(
        &self,
        filename: &str,
        timeout: Duration,
        authorize: &(dyn Fn() -> bool + Send + Sync),
    ) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(authorize(), "File authority changed while waiting");
        let open_body = [
            &0x80000004u32.to_be_bytes()[..],
            &swap_padded(filename.as_bytes()),
        ]
        .concat();
        self.send_request_guarded(Command::FileOpen, open_body, timeout, authorize)
            .await?;

        let info = self
            .send_request_guarded(
                Command::FileInfo,
                [2u32.to_be_bytes(), 0u32.to_be_bytes()].concat(),
                timeout,
                authorize,
            )
            .await?;
        if info.body.len() < 12 {
            anyhow::bail!("File info response too short");
        }
        let size = u32::from_be_bytes(info.body[8..12].try_into().unwrap()) as usize;
        anyhow::ensure!(
            size <= 32 * 1024 * 1024,
            "Native download exceeds 32 MiB safety limit"
        );
        if size == 0 {
            self.send_request_guarded(
                Command::FileClose,
                0u32.to_be_bytes().to_vec(),
                timeout,
                authorize,
            )
            .await?;
            return Ok(Vec::new());
        }

        let mut out = Vec::with_capacity(size);
        const CHUNK: usize = 0x2FEC;
        while out.len() < size {
            let length = CHUNK.min(size - out.len());
            let req = [0, size as u32, out.len() as u32, length as u32].map(u32::to_be_bytes);
            let req = req.concat();
            let resp = self
                .send_request_guarded(Command::FileRead, req, timeout, authorize)
                .await?;
            if resp.body.len() <= 16 {
                anyhow::bail!("File read returned no data");
            }
            let chunk = word_swap(&resp.body[16..]);
            let take = length.min(chunk.len());
            if take == 0 {
                anyhow::bail!("File read returned an empty chunk");
            }
            out.extend_from_slice(&chunk[..take]);
        }
        self.send_request_guarded(
            Command::FileClose,
            0u32.to_be_bytes().to_vec(),
            timeout,
            authorize,
        )
        .await?;
        out.truncate(size);
        Ok(out)
    }

    /// An error after dispatch is not a rollback; callers must report
    /// uncertainty and must never replay. Uploading bytes alone does not
    /// establish native show restoration.
    pub async fn upload_file(
        &self,
        filename: &str,
        data: &[u8],
        file_type: u32,
        timeout: std::time::Duration,
    ) -> anyhow::Result<()> {
        validate_filename(filename)?;
        anyhow::ensure!(
            data.len() <= 32 * 1024 * 1024,
            "Native upload exceeds 32 MiB safety limit"
        );
        let _file_lane = self.file_lane.lock().await;
        let total = data.len();
        let open_body = [
            &file_type.to_be_bytes()[..],
            &swap_padded(filename.as_bytes()),
        ]
        .concat();
        let resp = self
            .send_request(Command::FileOpen, open_body, timeout)
            .await?;
        if resp.body.len() < 8 || u32::from_be_bytes(resp.body[0..4].try_into().unwrap()) == 0 {
            anyhow::bail!("File open for upload refused");
        }
        let file_id = u32::from_be_bytes(resp.body[4..8].try_into().unwrap());

        const CHUNK: usize = 0x2FEC;
        let mut offset = 0usize;
        while offset < total {
            let length = CHUNK.min(total - offset);
            let header = [file_id, total as u32, offset as u32, length as u32];
            let mut body = header.map(u32::to_be_bytes).concat();
            body.extend_from_slice(&swap_padded(&data[offset..offset + length]));
            let ack = self.send_request(Command::PostFile, body, timeout).await?;
            if ack.body.len() < 4 || u32::from_be_bytes(ack.body[0..4].try_into().unwrap()) == 0 {
                anyhow::bail!("POST chunk not acknowledged");
            }
            offset += length;
        }
        let end_body = [file_id, total as u32, total as u32, 0].map(u32::to_be_bytes);
        let end = self
            .send_request(Command::PostFile, end_body.concat(), timeout)
            .await?;
        if end.body.len() < 4 || u32::from_be_bytes(end.body[0..4].try_into().unwrap()) != 0 {
            anyhow::bail!("END of POST not accepted");
        }
        self.send_request(Command::FileClose, file_id.to_be_bytes().to_vec(), timeout)
            .await?;
        Ok(())
    }
}

// This API names files, not paths. Never allow a NUL to select a different
// device-side name, and bound before constructing the request body.
fn validate_filename(filename: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !filename.is_empty()
            && filename.len() <= 255
            && filename != "."
            && filename != ".."
            && !filename
                .chars()
                .any(|c| c.is_control() || c == '/' || c == '\\'),
        "Expected a bounded native filename, not a path"
    );
    Ok(())
}

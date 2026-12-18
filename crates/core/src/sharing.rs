impl<S: Service> Controller<S> {
    fn announce(&mut self, quality: u16, audio: bool) -> Result<()> {
        if self.view.state != "connected" || self.view.sharing || self.view.watching {
            return Err(Failure::Screen);
        }
        let api = self.server.as_ref().ok_or(Failure::Screen)?;
        let v = api.post("rtc/announce", json!({"room_id":self.view.room}))?;
        self.shared.io.screen_failed.store(false, Release);
        self.announcement = Some(field(&v,"track_id")?.to_owned());
        self.view.quality = quality;
        self.view.game_audio = audio;
        self.view.sharing = true;
        Ok(())
    }

    fn end_share(&mut self) -> Result<()> {
        self.shared.io.stop_share();
        self.view.sharing = false;
        self.view.game_audio = false;
        self.view.capture = false;
        self.update_media();
        if let Some(api) = &self.server {
            let closed = self.screen.take().map(|s| s.close(api)).transpose();
            if let Some(id) = self.announcement.take() {
                api.post("rtc/watch", json!({"track_id":id,"watch":false}))?;
            }
            closed?;
        }
        Ok(())
    }

    fn watch(&mut self, id: String) -> Result<()> {
        if self.view.state != "connected" || self.view.sharing || self.view.watching {
            return Err(Failure::Screen);
        }
        let track = self.tracks().and_then(|tracks| tracks.iter().find(|t|
            t.id == id && t.kind == "screen" && t.owner_device_id != self.view.device_id))
            .ok_or(Failure::Screen)?;
        let owner = track.owner_device_id.clone();
        let api = self.server.as_ref().ok_or(Failure::Screen)?;
        api.post("rtc/watch", json!({"track_id":id,"watch":true}))?;
        self.watch = Some(Watch { owner, id, since: Instant::now(), pending: true });
        self.view.watching = true;
        Ok(())
    }

    fn end_watch(&mut self) -> Result<()> {
        self.shared.io.stop_watch();
        self.view.watching = false;
        let Some(watch) = self.watch.take() else { return Ok(()) };
        let tracks = self.tracks().unwrap_or_default().to_vec();
        if let (Some(api), Some(voice)) = (&self.server, &mut self.voice) {
            if watch.pending && tracks.iter().any(|t| t.id == watch.id) {
                api.post("rtc/watch", json!({"track_id":watch.id,"watch":false}))?;
            }
            voice.prune(api, &tracks, None)?;
            self.update_media();
        }
        Ok(())
    }

    fn sync_screen(&mut self, tracks: &[Track], changed: bool) {
        let screen = tracks.iter().find(|t| t.kind == "screen");
        if self.view.sharing {
            if let Err(e) = self.pump_share(screen, changed) {
                let cleanup = self.end_share();
                self.view.error = cleanup.err().unwrap_or(e).message();
                self.show();
            }
        } else if self.view.watching && let Err(e) = self.pump_watch(screen, tracks) {
            let cleanup = self.end_watch();
            self.view.error = cleanup.err().unwrap_or(e).message();
            self.show();
        }
    }

    fn pump_share(&mut self, track: Option<&Track>, changed: bool) -> Result<()> {
        if self.shared.io.screen_failed.swap(false, AcqRel) { return Err(Failure::Screen); }
        let Some(track) = track.filter(|t| t.owner_device_id == self.view.device_id) else {
            if changed { return Err(Failure::Screen); }
            return Ok(());
        };
        if track.viewers == 0 {
            if self.screen.is_some() && !track.waiting {
                let (q,a) = (self.view.quality, self.view.game_audio);
                self.end_share()?;
                self.announce(q, a)?;
                self.show();
            }
            return Ok(());
        }
        let api = self.server.as_ref().ok_or(Failure::Screen)?;
        if self.screen.is_none() {
            let mut session = api.open(&self.view.room)?;
            if let Err(e) = session.publish(api, Kind::Screen) {
                session.close(api)?;
                return Err(e);
            }
            self.screen = Some(session);
        }
        let session = self.screen.as_mut().ok_or(Failure::Screen)?;
        if !session.ready()? || self.view.capture { return Ok(()); }
        session.reveal(api, Kind::Screen)?;
        self.announcement = None;
        if self.view.game_audio {
            session.publish(api, Kind::ScreenAudio)?;
            session.reveal(api, Kind::ScreenAudio)?;
        }
        *lock(&self.shared.io.tx) = Some(VideoQueue { request: true, ..Default::default() });
        self.shared.io.capturing.store(true, Release);
        self.view.capture = true;
        self.update_media();
        self.show();
        Ok(())
    }

    fn pump_watch(&mut self, track: Option<&Track>, tracks: &[Track]) -> Result<()> {
        let watch = self.watch.as_mut().ok_or(Failure::Screen)?;
        let Some(t) = track.filter(|t| t.owner_device_id == watch.owner) else {
            self.end_watch()?;
            self.show();
            return Ok(());
        };
        if watch.pending && watch.since.elapsed().as_secs() > 30 { return Err(Failure::Screen); }
        if t.waiting {
            return if watch.pending { Ok(()) } else { Err(Failure::Screen) };
        }
        if !watch.pending && watch.id != t.id { return Err(Failure::Screen); }
        let api = self.server.as_ref().ok_or(Failure::Screen)?;
        let voice = self.voice.as_mut().ok_or(Failure::Screen)?;
        let before = voice.routes.len();
        if watch.pending {
            watch.id.clone_from(&t.id);
            voice.subscribe(api, t)?;
            watch.pending = false;
            *lock(&self.shared.io.rx) = Some(VideoQueue::default());
            self.shared.io.watching.store(true, Release);
        }
        if let Some(audio) = tracks.iter().find(|a| a.kind == "screen_audio" && a.owner_device_id == watch.owner) {
            voice.subscribe(api, audio)?;
        }
        if voice.routes.len() != before { self.update_media(); }
        Ok(())
    }
}

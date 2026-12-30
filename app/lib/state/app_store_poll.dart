part of 'app_store.dart';

// Single shell-driven engine drain and confirmation dispatch. Owns no timer.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStorePollContract {
  Future<void> pollMeters();
  void Function(Map<String, dynamic> frame)? get onFrame;
  Future<void> Function()? get beforeLoss;
  void Function()? get letGo;

  /// Drags end because the connection is lost. Nothing they set goes out.
  bool get _lettingGo;
  Future<void> _loseHost();
}

mixin _AppStorePoll on _AppStoreContext {
  int? _hostSession;

  /// Counts the connections to a host. Null without a host.
  int? get hostConnection => _hostSession;

  /// The host does not answer, so nothing that is changed here arrives. The
  /// values are the last ones.
  bool get hostLost => _hostLost;
  bool _hostLost = false, _losingHost = false;

  /// Also for the moment before it, in which the open page is kept.
  @override
  bool get losingHost => _hostLost || _losingHost;

  /// The kinds of failed polls that were told since the last good one. The next
  /// poll fails the same way, and has nothing new to say.
  final _toldFailures = <Type>{};

  @override
  Future<void> _loseHost() async {
    if (_hostLost ||
        _losingHost ||
        _api is! SessionEngineApi ||
        !engine.connected ||
        engine.driver == 'sim') {
      return;
    }
    _losingHost = true;
    try {
      _dropUnsent();
      _emptyMeters();
      await beforeLoss?.call();
    } finally {
      _losingHost = false;
      _hostLost = true;
      notifyListeners();
    }
  }

  @override
  bool _lettingGo = false;

  /// The mixer is gone. Every drag ends, and each control goes back to the last
  /// value that the mixer had. It stays like that until the mixer is back.
  void _dropUnsent() {
    _lettingGo = true;
    try {
      letGo?.call();
    } finally {
      _lettingGo = false;
    }
    _coalescer.clear();
    _panMotions.clear();
    _dropLinkedMotions();
    _dropScopedSends();
    _interruptGainFaders();
    _interruptFxEdits();
    _restoreStrips();
    engine.restoreMasterFaders();
    // Names and colours report their own result.
    _maps.pending.removeWhere((_, edit) => edit.value is! String);
    _forgetSent();
    _pollGainFaders();
    _invalidateDerived();
    _syncControlNotes();
    notifyListeners();
  }

  // ------------------------------------------------------------------
  // Single shared 80 ms ticker target (driven ONLY by the AppShell loop).
  // ------------------------------------------------------------------
  @override
  Future<void> pollMeters() async {
    if (_polling) return;
    _polling = true;
    try {
      await _pollOnce();
    } catch (error) {
      _stopPresetRecalls('The mixer did not confirm that change. Check the mixer.');
      rethrow;
    } finally {
      _polling = false;
    }
  }

  /// The mixer went away by itself.
  static bool _losesLink(Object frame) {
    if (frame is! String || !frame.contains('"link"')) return false;
    try {
      final e = jsonDecode(frame);
      return e is Map && e['type'] == 'link' &&
          const {'reconnecting', 'disconnected'}.contains(e['state']);
    } on FormatException {
      return false;
    }
  }

  static const _batch = 512;

  /// Frames that came in faster than one poll handles.
  final List<Object> _behind = [];
  Object? _behindSource;

  /// More is waiting than the last poll took. Poll again without a pause.
  bool get pollBehind => _behind.isNotEmpty;

  /// What the host was last told about the spectrum, and on which connection.
  /// Null when it is not known.
  bool? _spectrumTold;
  Object? _spectrumSource;

  /// Whether somebody can see the window. The pages of a hidden one stay as
  /// they are, but it needs no levels and no spectrum.
  bool inSight = true;

  /// A spectrum is most of what a host sends, and it comes for every device as
  /// soon as one of them looks at it. Only an open equalizer page needs it,
  /// and live help.
  void _tellSpectrum() {
    if (!engine.connected || _api is LastKnownEngine) return;
    if (_spectrumSource != _behindSource) _spectrumTold = null;
    final source = _spectrumSource = _behindSource;
    final shown =
        inSight &&
        (_liveListens || _audioSpectrum.shown || _spectrum.shown);
    if (_spectrumTold == shown) return;
    _spectrumTold = shown;
    unawaited(
      _command(_clientId, Cmds.spectrum(shown)).then((_) {}, onError: (_) {
        // The next poll says it again.
        if (_spectrumSource == source) _spectrumTold = null;
      }),
    );
  }

  /// The host is told after this time without a level on the page, so that a
  /// short look at another page changes nothing.
  static const _metersLinger = 3000;

  /// A page waits this long at most for its first levels.
  static const _metersReturn = 1000;

  /// The host was told that no levels are shown, on [_metersSource].
  bool _metersOff = false;
  Object? _metersSource;
  double _metersShownAt = 0;

  /// When the levels were asked for again. Null once they are here.
  double? _metersAskedAt;
  double _metersReadAt = double.negativeInfinity;

  /// Levels are read without a listener. To be repeated while that goes on.
  void readMeters() => _metersReadAt = _nowMs();

  /// Levels come many times each second, and most pages show none. Whether
  /// there are any to show now.
  bool _tellMeters(double now) {
    if (_metersSource != _behindSource) {
      // A new connection starts with levels.
      _metersSource = _behindSource;
      _metersOff = false;
      _metersAskedAt = null;
      _metersShownAt = now;
    }
    if (!engine.connected || _api is LastKnownEngine) {
      _metersShownAt = now;
      return true;
    }
    if (inSight && _metersShown ||
        (now - _metersReadAt).abs() < _metersReturn) {
      _metersShownAt = now;
      if (_metersOff) {
        _metersAskedAt = now;
        _sendMeters(true);
      }
    } else if (!_metersOff && (now - _metersShownAt).abs() > _metersLinger) {
      _metersAskedAt = null;
      _restMeters();
      _sendMeters(false);
    }
    if (_metersOff) return false;
    if (_metersAskedAt case final asked?
        when engine.meters.isEmpty && (now - asked).abs() < _metersReturn) {
      return false;
    }
    _metersAskedAt = null;
    return true;
  }

  void _sendMeters(bool on) {
    _metersOff = !on;
    final source = _metersSource;
    unawaited(
      _command(_clientId, Cmds.meters(on)).then((_) {}, onError: (_) {
        // The next poll says it again.
        if (_metersSource == source) _metersOff = on;
      }),
    );
  }

  /// The next frames, in order. A long queue is fetched whole, so values that
  /// a later connection in it replaces are left out before they cost any time.
  Future<List<Object>> _drain() async {
    final transport = _api;
    for (var full = true; full;) {
      final client = _clientId;
      final next = await _api.poll(client, _batch);
      // Another client or a replaced host connection starts with its own frames.
      final source = (
        client,
        transport is SessionEngineApi ? transport.polledSession : null,
      );
      if (source != _behindSource) _behind.clear();
      _behindSource = source;
      full = next.length >= _batch;
      if (!full && _behind.isEmpty) return next;
      _behind.addAll(next);
    }
    _dropReplaced(_behind);
    final count = math.min(_batch, _behind.length);
    final frames = _behind.sublist(0, count);
    _behind.removeRange(0, count);
    return frames;
  }

  /// Values that fill in the pages while a mixer is read. They come with every
  /// poll then, and each notify builds all strips again, so [_gather] shows
  /// them together. Faders, mutes and pans do not wait: they have notifiers.
  static const _fillTypes = {
    'param',
    'params',
    'solo',
    'mute_group',
    'mute_group_assign',
    'subgroup_assign',
    'fx',
  };
  static const _fillPauseMs = 150;
  double _filledAt = 0;
  bool _fillWaits = false;

  /// Whether to notify now. [filled] when this poll brought such values.
  bool _gather(double now, {required bool dirty, required bool filled}) {
    _fillWaits |= filled;
    if (!dirty && !_fillWaits) return false;
    final load = engine.loadProgress;
    final loading =
        engine.connected && load != null && load.levelsReady && !load.finished;
    if (!dirty && loading && (now - _filledAt).abs() < _fillPauseMs) {
      return false;
    }
    _filledAt = now;
    _fillWaits = false;
    return true;
  }

  static final _valueFrame = RegExp(
    r'^\{"type":"(?:params|solo|subgroup_assign|mute_group_assign)"',
  );

  /// A new connection clears every mixer value ([EngineState.applyFrame]), so
  /// the ones queued before it would be read for nothing. The first epoch of a
  /// client only ends its initial values, and a loaded mixer keeps its last
  /// ones for the saved view.
  void _dropReplaced(List<Object> frames) {
    if (engine.loadProgress?.finished == true) return;
    var epoch = engine.syncEpoch, end = 0;
    for (final (i, frame) in frames.indexed) {
      if (frame is! String || !frame.startsWith('{"type":"sync_epoch"')) {
        continue;
      }
      final next = (jsonDecode(frame) as Map)['epoch'];
      if (next is! int) return;
      if (epoch != null && next != epoch) end = i;
      epoch = next;
    }
    if (end == 0) return;
    frames.replaceRange(0, end, [
      for (final frame in frames.take(end))
        if (frame is! String || !_valueFrame.hasMatch(frame)) frame,
    ]);
  }

  Future<void> _pollOnce() async {
    final now = _nowMs();
    _pollDestinationEdits(now);
    _pollAssignmentEdit(now);
    _pollSettings(now);
    _pollUndo(now);
    for (final key in _nameEdits.keys.toList()) {
      if (now >= (_nameEditDeadlines[key] ?? double.negativeInfinity)) {
        _finishNameEdit(key,
            'Not confirmed. Check the name.');
      }
    }
    for (final entry in _appearanceEdits.entries.toList()) {
      final error = _appearanceEditError(entry.value.target, entry.value.field);
      if (error != null || now >= entry.value.deadline) {
        _finishAppearanceEdit(
            entry.key,
            error ??
                'Not confirmed. Check the ${entry.value.field}.');
      }
    }
    _pollLibrary(now);
    _pollNativeLibrary(now);
    _pollRouteStep(now);
    _pollLevelFades(now);
    _pollInputLink(now);
    _pollMixDraft();
    _pollMixCopy(now);
    _pollLayerAction(now);
    _pollLocalGroups();
    _pollMonitorGroup(now);
    _pollSendTaps(now);
    _pollSceneFiles(now);
    _pollPrepared(now);
    _pollLan(now);
    _pollSetup(now);
    _pollMixerName(now);
    _pollLetGo(now);
    _pollFeedbackEq(now);
    _pollGain();
    _pollPresetRecalls(now);
    if (_pollSent(now)) notifyListeners();
    final expired = ps.sweepPending(_maps.pending, now, ps.confirmTimeoutMs);
    if (expired.isNotEmpty) {
      var refused = false;
      for (final MapEntry(:key, value: edit) in expired.entries) {
        _finishNameEdit(key, 'The mixer did not confirm the new name.');
        final split = ps.splitKey(key);
        if (split == null) continue;
        final Object? actual = switch (split.id) {
          'fader' => _confirmedFader[split.ch],
          'mute' => _confirmedMute[split.ch],
          _ => _maps.confirmed[split.ch]?[split.id],
        };
        // Names and sends report their own result.
        if (split.id != 'name' &&
            !edit.held &&
            ps.jumpsBack(edit.value, actual)) {
          refused = true;
        }
        if (split.id == 'fader') {
          final confirmed = _confirmedFader[split.ch];
          if (confirmed != null) {
            for (final s in engine.strips) {
              if (s.ch == split.ch) s.fader = confirmed;
            }
          }
        } else if (split.id == 'mute') {
          final confirmed = _confirmedMute[split.ch];
          if (confirmed != null) {
            for (final s in engine.strips) {
              if (s.ch == split.ch) s.muted = confirmed;
            }
          }
        }
      }
      if (refused && engine.connected && !losingHost) {
        _reportControlNotice(
          engine.mixerSilent
              ? 'There was no answer in time.'
              : 'The mixer did not accept that change.',
        );
      }
      // Confirm-timeout revert: caches + strip notifiers stay in sync,
      // then one structural notify (rare path, not the drag hot path).
      _invalidateDerived();
      _syncControlNotes();
      notifyListeners();
    }
    List<Object> frames;
    // Hot meter path (20 Hz): compact binary frames fan straight into
    // the meter notifiers with no JSON parse/alloc. Non-meter events seen
    // here are set aside server-side and come back through poll() below,
    // so the JSON fallback stays lossless. A missing `pollBinary` (stale
    // native library) latches binary off; JSON meters keep rendering.
    if (_binaryMeters) {
      try {
        final blob = await _api.pollBinary(_clientId, 512);
        for (final frame in splitBinaryBatch(blob)) {
          applyBinaryFrame(frame, synchronize: false);
        }
      } catch (_) {
        _binaryMeters = false;
      }
    }
    try {
      frames = await _drain();
      _toldFailures.clear();
    } catch (e) {
      final told = !_toldFailures.add(e.runtimeType);
      // An edit that was made meanwhile still ends here.
      _interruptFxEdits();
      _stopPresetRecalls('The mixer did not confirm that change. Check the mixer.');
      _interruptAssignmentEdit(
          'The connection was lost. Check the mixer.');
      _failNameEdits(
          'The connection was lost. Check the name.');
      final lost = _loseHost();
      if (!told || _transportError.isEmpty) _noteTransportError(e);
      await lost;
      // Binary telemetry may already have arrived before the control drain
      // failed. Publish it once even on this early-return path.
      _syncMeters(now);
      return; // never crash the meter loop on a transport hiccup
    }
    var dirty = false, filled = false;
    // Master frames update separate output maps. Strip frames also carry a
    // channel, so repeated echoes in this drain need just one refresh each.
    final touchedStrips = <int>{};
    final touchedEq = <(int, String)>{};
    final touchedValues = <(int, String)>{};
    final transport = _api;
    if (beforeLoss case final before?
        when engine.connected &&
            engine.driver != 'sim' &&
            (transport is SessionEngineApi &&
                    _hostSession != null &&
                    transport.polledSession != _hostSession ||
                frames.any(_losesLink))) {
      _dropUnsent();
      _emptyMeters();
      await before();
    }
    if (transport is SessionEngineApi &&
        transport.polledSession != _hostSession) {
      final replacement = _hostSession != null;
      _hostSession = transport.polledSession;
      engine.beginHostSession(replacement: replacement);
      if (replacement) {
        _clearSessionValues();
        // Replies from the previous socket cannot resolve this attachment.
        _libraryRequests.clear();
        _libraryRecalls.clear();
        _interruptPrepared('The connection changed. Check the mixer.');
        _libraryGeneration++;
      }
      dirty = true;
    }
    var controlsTouched = false, allTouched = false, channelRead = false;
    for (final f in frames) {
      try {
        if (f is BinaryFrame) {
          engine.applyBinary(f);
          continue;
        }
        final e = jsonDecode(f as String);
        if (e is! Map<String, dynamic>) continue;
        // Sample-only updates never change session, control or write state.
        // Keep measured spectrum peaks from every accepted frame in the batch.
        switch (e['type']) {
          case 'meters':
          case 'gr':
          case 'taps':
          case 'output_meters':
          case 'output_levels':
          case 'dynamics_meters':
          case 'automix_gain':
          case 'gr_batch':
          case 'automix_gain_batch':
          case 'spectrum':
          case 'audio_spectrum':
            engine.applyFrame(e);
            if (e['type'] == 'audio_spectrum') _syncSpectrum();
            continue;
        }
        if (e['type'] == 'route_step_result') {
          _receiveRouteStep(e);
          continue;
        }
        if (e['type'] == 'level_fade_result') {
          _receiveLevelFade(e);
          continue;
        }
        if (e['type'] == 'input_link_result') {
          _receiveInputLink(e);
          continue;
        }
        if (e['type'] == 'mix_draft_result') {
          _receiveMixDraft(e);
          continue;
        }
        if (e['type'] == 'mix_copy_result') {
          _receiveMixCopy(e);
          continue;
        }
        if (e['type'] == 'layer_action_result') {
          _receiveLayerAction(e);
          continue;
        }
        if (e['type'] == 'send_tap_batch_result') {
          _receiveSendTaps(e);
          continue;
        }
        if (e['type'] == 'local_group_result' ||
            e['type'] == 'processor_group_result') {
          _receiveLocalGroup(e);
          continue;
        }
        if (e['type'] == 'shared_groups') {
          if (_receiveSharedGroups(e)) dirty = true;
          continue;
        }
        if (e['type'] == 'monitor_group_result') {
          _receiveMonitorGroup(e);
          continue;
        }
        if (e['type'] == 'local_library_document') {
          _receiveLibraryDocument(e);
          continue;
        }
        if (e['type'] == 'scene_file_result') {
          _receiveSceneFile(e);
          continue;
        }
        if (e['type'] == 'prepare_result' ||
            e['type'] == 'prepare_progress') {
          _receivePrepared(e);
          continue;
        }
        if (e['type'] == 'mixer_name_result') {
          _receiveMixerName(e);
          continue;
        }
        if (e['type'] == 'spectrum_target_result') {
          if (_receiveSpectrumTarget(e)) dirty = true;
          continue;
        }
        if (e['type'] == 'feedback_eq_result') {
          _receiveFeedbackEq(e);
          continue;
        }
        if (e['type'] == 'gain_compensation_result') {
          if (_receiveGain(e)) dirty = true;
          continue;
        }
        if (e['type'] == 'fx_param_result' || e['type'] == 'fx_type_result') {
          _receiveFxResult(e);
          continue;
        }
        if (e['type'] == 'setup_action_result') {
          _receiveSetup(e);
          continue;
        }
        if (e['type'] == 'lan_result') {
          _receiveLan(e);
          continue;
        }
        onFrame?.call(e);
        final previousSession = engine.session;
        final interrupted = e['type'] == 'link' &&
            e['state'] == 'reconnecting' &&
            engine.connected &&
            engine.capsReady &&
            engine.syncEpoch != null &&
            engine.linkIp.isNotEmpty &&
            engine.linkIp == e['ip'];
        if (e['type'] == 'error') {
          if (_endRefused(e)) {
            dirty = true;
            continue;
          }
          if (_retryLinkedEdit(e)) continue;
          _errorRevision++;
        }
        final notSent = _observeNotSent(e);
        if (notSent != null) dirty = true;
        if (_observeScopedSend(e)) continue;
        final controlOnly = _controlOnlyFrame(e);
        if (controlOnly && _isFirstReading(e)) channelRead = true;
        final previousMixerName = engine.linkName;
        final previousPolicy = engine.clientPolicy;
        if (e['type'] == 'native_controls_invalidated' &&
            e['epoch'] == engine.syncEpoch) {
          _beforeReread();
        }
        var frameDirty = engine.applyFrame(e);
        for (final (ch, field) in engine.takeGone()) {
          _maps.confirmed[ch]?.remove(field);
          _presetVerifiedFields[ch]?.remove(field);
          if (field == 'fader') _confirmedFader.remove(ch);
          if (field == 'mute') _confirmedMute.remove(ch);
        }
        if (engine.destinationsWanted) {
          engine.destinationsWanted = false;
          _send(Cmds.wholeDestinations());
        }
        if (e['type'] == 'native_controls_invalidated' && frameDirty) {
          const reason = 'This was changed on the mixer. Open it again.';
          _invalidatePresetOperations(reason);
          _interruptAssignmentEdit(reason);
          _failNameEdits(reason);
          _coalescer.clear();
          // A fader under a finger stays there. Its level was sent above.
          _maps.pending.removeWhere((key, _) => !_levelEdit.hasMatch(key));
          _forgetSent();
          _presetVerifiedFields.clear();
          _forgetReviewed();
        }
        if (transport is SessionEngineApi &&
            e['type'] == 'hello' && frameDirty) {
          // Never release a delayed edit at the permission boundary.
          _invalidateAccess();
          transport.confirmSession(_hostSession!);
          if (engine.localLibrary == null) refreshLocalLibrary();
        } else if (!identical(previousPolicy, engine.clientPolicy)) {
          _invalidateAccess();
        }
        if (e['type'] == 'link' && engine.linkName != previousMixerName) {
          _observeMixerNameChange();
        }
        if (e['type'] == 'caps') {
          _forgetReviewed();
          _observeInputPresetCatalogue();
        }
        _observeOutputProcessingContext();
        if (e['type'] == 'input_processor_result') {
          _receiveInputProcessorResult(e);
        }
        if (e['type'] == 'fx_preset_result') {
          _receiveFxPresetResult(e);
        }
        if (e['type'] == 'destination_control_result') {
          _receiveDestinationResult(e);
        }
        if (e['type'] == 'native_library_result') {
          _receiveNativeLibrary(e);
          frameDirty = true;
        }
        if (e['type'] == 'local_library_recall_result') {
          _receiveLibraryRecall(e);
          _clearUndo();
          frameDirty = true;
        } else if (e['type'] == 'local_library_result') {
          _receiveLibraryResult(e);
          frameDirty = true;
        } else if (e['type'] == 'local_library_status' &&
            LocalLibraryStatus.fromJson(e) == engine.localLibrary &&
            engine.localLibrary != null) {
          final status = engine.localLibrary!;
          for (final query in _libraryQueries.toList()) {
            _checkLibraryQuery(query, _nowMs());
            if (!query.done.isCompleted) query.done.complete(status);
          }
          _libraryQueries.clear();
        } else if (e['type'] == 'device_operation_complete') {
          _receiveForgetSavedMixersResult(e);
        }
        if (previousSession != engine.session) {
          _clearSessionValues(keepView: interrupted);
          dirty = true;
        }
        _receiveAssignmentEvent(e);
        _confirmEcho(e);
        if (_observeSent(e)) dirty = true;
        if (_observeMixCopy(e)) dirty = true;
        if (frameDirty) _observeGain();
        // A value may change and return in the same poll batch.
        _observeLayerValues(e);
        _observeGainFader(e);
        if (frameDirty || controlOnly) _musicianTargets.observe();
        if (_panMotions.isNotEmpty) {
          for (final motion in _panMotions.values.toList()) {
            motion.observe(e);
          }
        }
        _observeLinkedMotions(e);
        if (e['type'] == 'error' || notSent != null) {
          final reason = notSent?.message ?? plainError(e['message']);
          _stopPresetRecalls(
              'The recall stopped. $reason Check the last setting.');
          final ch = (e['ch'] as num?)?.toInt();
          // Colours, icons, names and solos are sent without an id of their own.
          final other = e['request_id'] != null;
          if (!other && _takeBackSolos(ch)) dirty = true;
          for (final key in _appearanceEdits.keys.toList()) {
            if (other) break;
            if (ch == null || ps.splitKey(key)?.ch == ch) {
              _finishAppearanceEdit(key,
                  'The mixer did not accept the ${_appearanceEdits[key]!.field}. $reason');
            }
          }
          for (final key in _nameEdits.keys.toList()) {
            if (other) break;
            if (ch == null || ps.splitKey(key)?.ch == ch) {
              _finishNameEdit(key,
                  'The mixer did not accept the name. $reason');
            }
          }
        }
        if (e['type'] == 'state' && !frameDirty) {
          _busRowsCache = null;
          controlsTouched = allTouched = true;
        } else if (controlOnly) {
          // Control echo (strip/send/main/bus): the strip
          // notifiers pick it up below, no global rebuild.
          controlsTouched = true;
          if (e['type'] == 'param' || e['type'] == 'params') {
            final ch = e['ch'];
            if (ch is num) touchedStrips.add(ch.toInt());
            final fields = e['type'] == 'param'
                ? [e['field']]
                : (e['values'] as Map).keys;
            for (final field in fields) {
              if (ch is num && field is String && _eqHotField.hasMatch(field)) {
                touchedEq.add((ch.toInt(), field));
              }
              if (ch is num &&
                  field is String &&
                  _movesAlone(ch.toInt(), field)) {
                touchedValues.add((ch.toInt(), field));
              }
            }
          }
        } else if (frameDirty) {
          if (_fillTypes.contains(e['type'])) {
            filled = true;
          } else {
            dirty = true;
          }
        }
      } catch (error) {
        _stopPresetRecalls('The mixer did not confirm that change. Check the mixer.');
        _noteTransportError(plainError(error, fallback: 'An answer of the mixer could not be read.'));
      }
    }
    if (_online != engine.connected) {
      _online = engine.connected;
      dirty = true;
    }
    _pollLibrary(_nowMs());
    if (_expireSpectrumRequest(now)) dirty = true;
    _pollScopedSends();
    _pollFxEdits();
    for (final motion in _panMotions.values.toList()) {
      motion.settle();
    }
    _pollLinkedMotions();
    _pollPresetRecalls(_nowMs());
    // A successful poll carrying control traffic clears a stale transport
    // failure so a transient hiccup does not stick forever.
    if (_transportError.isNotEmpty && frames.isNotEmpty) {
      _transportError = '';
      dirty = true;
    }
    if (_hostLost && frames.isNotEmpty) {
      _hostLost = false;
      dirty = true;
    }
    _pollGainFaders();
    if (_pollValues(_nowMs())) dirty = true;
    if (_pollSolos(_nowMs())) dirty = true;
    if (_online && engine.strips.isNotEmpty) {
      _demo = engine.driver == 'sim';
    }
    if (_tellMeters(now)) {
      _syncMeters(now);
    } else {
      engine.expireMeterSamples();
      _syncSpectrum();
    }
    _tellSpectrum();
    // Push any control traffic (local optimistic writes already did; echoes
    // land here) into the stable per-strip notifiers. ValueNotifiers only
    // wake their own strip; the shell/page ListenableBuilders stay quiet.
    if (dirty || filled) {
      _invalidateDerived();
      if (_bank.startsWith('view:') && !banks.any((b) => b.key == _bank)) {
        _bank = _bankRanges.keys.firstOrNull ?? 'ch1';
        _invalidateDerived();
      }
    }
    if (controlsTouched || dirty || filled) {
      _syncControlNotes(
          channels: dirty || filled || allTouched ? null : touchedStrips);
    }
    final fills = filled || _fillWaits;
    if (_gather(_nowMs(), dirty: dirty, filled: filled)) {
      // A curve that was drawn before its values came has had no edit.
      if (fills) _noteAllEq();
      notifyListeners();
    } else {
      if (channelRead) _notifyOpenChannel();
      for (final (ch, field) in touchedEq) {
        _noteEq(ch, field);
      }
      for (final (ch, field) in touchedValues) {
        _noteValue(ch, field);
      }
    }
  }

  // Binary fan-in for the meter hot path; bad frames decode to null and are skipped.
  void applyBinaryFrame(Uint8List bytes, {bool synchronize = true}) {
    final f = parseBinary(bytes);
    if (f == null) return;
    engine.applyBinary(f);
    // Meter/GR/tap frames do not change topology or derived control lists.
    // During a drain, publish only the final batch snapshot so every frame
    // does not walk every strip and wake its meter painters independently.
    if (synchronize) _syncMeters(_nowMs());
  }

  // Control-only frames ride notifiers without setting the global dirty flag.

  static const _stripControlFields = {'fader', 'mute', 'muted', 'pan'};

  static final _sendHotField = RegExp(r'^send[1-9]\d*_(pan|level)$');

  // Frequency, gain and Q of a band move with every step of a drag.
  static final _eqHotField =
      RegExp(r'^(hpf_freq|eq[1-9]\d*_(freq|gain|q))$');

  bool _isHotControlField(String field) =>
      _stripControlFields.contains(field) ||
      (_gainFadersActive && field == 'gain') ||
      _sendHotField.hasMatch(field) ||
      _eqHotField.hasMatch(field);

  /// A reading that arrives as a parameter each time a channel is opened. Its
  /// meter follows the measurements, so only the first one changes a screen.
  /// No strip shows it, so the strips stay as they are.
  bool _isMeterField(String field) =>
      field == _providerLeaf(engine, 'provider:automix_gain');

  /// Whether an error names a request that waits here. It ends that request
  /// and says nothing about any other.
  bool _endRefused(Map<String, dynamic> e) {
    final id = e['request_id'];
    if (id is! String) return false;
    final reason = plainError(e['message']);
    return _refuseLibrary(id, reason) ||
        _refusePrepared(id, reason) ||
        _refuseSceneFile(id, reason) ||
        _refuseFxPreset(id, reason) ||
        _refuseDestination(id, reason);
  }

  bool _isFirstReading(Map<String, dynamic> e) {
    final ch = e['ch'], values = e['values'], field = e['field'];
    if (ch is! num) return false;
    return [
      if (values is Map) ...values.keys else field,
    ].any((f) =>
        f is String && _isMeterField(f) && !engine.valueKnown(ch.toInt(), f));
  }

  bool _controlOnlyFrame(Map<String, dynamic> e) {
    final ch = e['ch'];
    bool isHot(String field) =>
        _isHotControlField(field) ||
        _isMeterField(field) ||
        ch is num && _movesAlone(ch.toInt(), field);
    switch (e['type']) {
      case 'group_mutes':
        return true;
      case 'param':
        final field = e['field'] as String?;
        if (field == 'mute' || field == 'muted') _busRowsCache = null;
        return field != null && isHot(field);
      case 'params':
        final values = e['values'];
        if (values is! Map || values.isEmpty) return false;
        if (values.containsKey('mute') || values.containsKey('muted')) {
          _busRowsCache = null;
        }
        return values.keys.every((k) => k is String && isHot(k));
      case 'master':
      case 'main':
      case 'bus':
      case 'subgroup':
        // Row status is cached, but control echoes stay on the notifier path.
        _busRowsCache = null;
        return true;
      default:
        return false;
    }
  }

  static final _levelLane = RegExp(
    r'^(?:(?:master_)?(?:fader|mute):|param:\d+:send[1-9]\d*_level$)',
  );
  static final _levelEdit = RegExp(r'^\d+:(?:fader|mute|send[1-9]\d*_level)$');

  /// A console setting changed, and all values are read again. The levels and
  /// mutes that were set until now still go out: each is one value that does
  /// not build on another one.
  void _beforeReread() {
    _coalescer.flushWhere(_levelLane.hasMatch);
    _verifiedBefore = {
      for (final MapEntry(key: ch, value: known) in engine.knownValues.entries)
        ch: {
          for (final field in known)
            if (_verifiedForGuard(ch, field)) field,
        },
    };
  }

  void _confirmEcho(Map<String, dynamic> e) {
    switch (e['type']) {
      case 'param_invalidated':
        final ch = (e['ch'] as num?)?.toInt();
        final fields = e['fields'];
        if (ch == null || fields is! List) return;
        for (final field in fields.whereType<String>()) {
          if (engine.valueKept(ch, field)) continue;
          _maps.confirmed[ch]?.remove(field);
          _maps.pending.remove(ps.pendingKey(ch, field));
          _presetVerifiedFields[ch]?.remove(field);
        }
        _invalidateDerived();
        break;
      case 'param':
        final ch = (e['ch'] as num?)?.toInt();
        final field = e['field'] as String?;
        final v = e['value'];
        if (ch == null || field == null || v == null) return;
        final pv = v as ps.ParamValue;
        ps.applyParams(_maps, ch, {field: pv});
        final verified = _recordParameterAuthority(e, ch, field);
        if (verified || e['authority'] == 'accepted') {
          _confirmPresetValue(ch, field, pv, verified: verified);
        }
        if (field == 'fader' && v is num) {
          _confirmedFader[ch] = v.toDouble();
        } else if ((field == 'mute' || field == 'muted') && v is bool) {
          _confirmedMute[ch] = v;
        }
        _invalidateDerived();
        break;
      case 'params':
        final ch = (e['ch'] as num?)?.toInt();
        final values = e['values'];
        if (ch == null || values is! Map) return;
        final pv = <String, ps.ParamValue>{
          for (final kv in values.entries)
            if (kv.key is String && ps.validValue(kv.value))
              kv.key as String: kv.value as ps.ParamValue,
        };
        ps.applyParams(_maps, ch, pv);
        if (pv['fader'] is num) {
          _confirmedFader[ch] = (pv['fader'] as num).toDouble();
        }
        final mute = pv['mute'] ?? pv['muted'];
        if (mute is bool) _confirmedMute[ch] = mute;
        for (final kv in pv.entries) {
          final verified = _recordParameterAuthority(e, ch, kv.key);
          final authority = e['authority'];
          if (verified ||
              (authority is Map && authority[kv.key] == 'accepted')) {
            _confirmPresetValue(ch, kv.key, kv.value, verified: verified);
          }
        }
        _invalidateDerived();
        break;
      case 'state':
        final raw = (e['strips'] as List?) ?? const [];
        for (final s in raw) {
          if (s is! Map) continue;
          final ch = (s['ch'] as num?)?.toInt();
          if (ch == null) continue;
          final f = s['fader'], m = (s['muted'] ?? s['mute']);
          ps.applyParams(_maps, ch, {
            if (f is num) 'fader': f,
            if (m is bool) 'mute': m,
          });
          if (f is num) {
            _confirmedFader[ch] = f.toDouble();
          }
          if (m is bool) {
            _confirmedMute[ch] = m;
          }
        }
        _invalidateDerived();
        break;
    }
  }
}

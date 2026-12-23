part of 'app_store.dart';

// Connection lifetime, command transport and visible errors.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreSessionContract {
  bool get _online;
  set _online(bool value);
  bool get _demo;
  set _demo(bool value);

  String get _transportError;
  set _transportError(String value);
  int get _errorRevision;
  set _errorRevision(int value);

  void _noteTransportError(Object e);
  void _clearSessionValues({bool keepView = false});
  void _send(String json);
}

mixin _AppStoreSession on _AppStoreContext {
  // --- connection (phase/message/host, reduced) ---
  @override
  bool _online = false;
  @override
  bool _demo = true;

  // --- visible transport errors (never silently swallowed) ---
  // Engine `error` frames already land in engine.error; poll/cmd transport
  // failures (socket/FFI hiccups) previously vanished in catch (_). They
  // now surface here so the Link tab can render them.
  @override
  String _transportError = '';
  // Each received failure is distinct even when its message repeats.
  @override
  int _errorRevision = 0;

  // ------------------------------------------------------------------
  // Lifecycle
  // ------------------------------------------------------------------

  // Attach to a booted client id, then resync.

  Future<void> attach(String clientId) async {
    _forgetReviewed();
    _panMotions.clear();
    _interruptFeedbackEq();
    _interruptGain();
    _ownedSolo = null;
    _ownedManualSolos.clear();
    _soloWanted.clear();
    _interruptScopedSends();
    _interruptRouteStep();
    _interruptInputLink();
    _interruptMixDraft();
    _interruptMixCopy();
    _interruptGainFaders();
    _interruptLayerAction();
    _interruptLocalGroups();
    _interruptMonitorGroup();
    _interruptSendTaps();
    _invalidatePresetOperations('Connection changed. Reopen presets.');
    _interruptAllLibrary('Engine attachment changed.');
    _interruptForgetSavedMixers('Engine attachment changed.');
    _libraryRequests.clear();
    _libraryRecalls.clear();
    _libraryGeneration++;
    engine.resetLocalLibraryStatus();
    if (_clientId != clientId) {
      engine.clientId = '';
      if (engine.awaitClientPolicy()) _invalidateAccess();
    }
    _clientId = clientId;
    _binaryMeters = true; // re-arm: a fresh attach may carry a new library
    try {
      await _api.resync(clientId);
    } catch (e) {
      // transports may not implement resync; anything else is visible.
      _noteTransportError(e);
    }
    refreshLocalLibrary();
    _invalidateDerived();
  }

  void setOnline(bool v) {
    if (!v) _stopPresetRecalls('Connection changed or lost. Reopen presets.');
    if (_online == v) return;
    if (!v) {
      _interruptMixDraft();
      _clearUndo();
    }
    _online = v;

    _invalidateDerived(); // groups renders an offline placeholder
    notifyListeners();
  }

  // Most recent poll or cmd transport failure, or '' when none.

  String get transportError => _transportError;

  // Selection only. The row list can be empty during a transport outage.
  String get selectedMixId => _busId;

  // Transport failure wins because it explains silent probes, else the engine error frame.

  String get visibleError =>
      _transportError.isNotEmpty ? _transportError : engine.error;

  @override
  void _noteTransportError(Object e) {
    _expireOpenControls();
    _panMotions.clear();
    _interruptFeedbackEq();
    _interruptGain();
    _interruptScopedSends('Send unconfirmed. Check the connection.');
    _interruptRouteStep();
    _interruptInputLink();
    _interruptMixDraft();
    _interruptMixCopy();
    _interruptGainFaders();
    _interruptLayerAction();
    _interruptLocalGroups();
    _interruptMonitorGroup();
    _interruptSendTaps();
    _interruptDestinationEdits(
        'Connection error; the destination setting may have changed.');
    _interruptForgetSavedMixers(
        'A transport error interrupted address clearing. ${plainError(e)}');
    _interruptAllLibrary(
        'A transport error interrupted the library operation. ${plainError(e)}');
    _stopPresetRecalls('A connection error interrupted recall. ${plainError(e)} '
        'The last setting may have changed; its result is uncertain.');
    final s = '$e';
    _errorRevision++;
    _transportError = s;

    notifyListeners();
  }

  // Clear both error displays; the engine re-sets its own on the next error frame.

  void clearErrors() {
    _transportError = '';
    engine.error = '';
    notifyListeners();
  }

  @override
  void _send(String json) {
    unawaited(_command(_clientId, json).then((_) {}, onError: (e) {
      unawaited(_loseHost());
      _noteTransportError(e);
    }));
  }

  /// Meters are only sent while this device is looked at. A connection that is
  /// gone needs no word: the next one starts with meters.
  /// False when it could not be sent.
  Future<bool> setQuiet(bool on) async {
    if (_api is LastKnownEngine) return true;
    try {
      await _command(_clientId, Cmds.quiet(on));
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Sends what still waits for its turn. A timer that sleeps with the device
  /// would send it when the app shows again, over what was set meanwhile.
  void sendWaitingEdits() => _coalescer.flushAll();

  // Raw Cmd JSON write for commands with no dedicated store method.

  void sendRaw(String json) {
    _prepareConnectionCommand(json);
    _send(json);
  }

  @override
  void _clearSessionValues({bool keepView = false}) {
    _expireOpenControls();
    _forgetReviewed();
    _panMotions.clear();
    _interruptFeedbackEq();
    _interruptGain();
    _ownedSolo = null;
    _ownedManualSolos.clear();
    _soloWanted.clear();
    _interruptScopedSends();
    _interruptRouteStep();
    _interruptInputLink();
    _interruptMixDraft();
    _interruptMixCopy();
    _interruptLayerAction();
    _interruptLocalGroups();
    _interruptMonitorGroup();
    _interruptSendTaps();
    _stopNativeLibrary();
    _interruptDestinationEdits(
        'Connection changed; the destination setting may have changed.');
    _interruptAllLibrary(
        'Connection changed while waiting for the library result.');
    _interruptForgetSavedMixers('Connection changed during address clearing.');
    _presetVerifiedFields.clear();
    _invalidatePresetOperations('Connection changed or lost. Reopen presets.');
    _interruptAssignmentEdit('Connection changed or lost. Reopen Quick Assign.');
    _interruptSetting('The mixer changed');
    _clearUndo();
    _failNameEdits('Connection changed or lost. Reopen the name editor.');
    _coalescer.clear();
    _maps.confirmed.clear();
    _interruptGainFaders(reset: true);
    _maps.pending.clear();
    _forgetSent();
    _confirmedFader.clear();
    _confirmedMute.clear();
    // During a health check the driver still owns the same topology. Drop
    // every pending edit above, but never redirect monitor faders to Main.
    if (!keepView) {
      _bank = 'view:all';
      _outputProcessingTarget = null;
      _busId = 'main';
    }
    _focusCh = null;
    _forgetSpectrumTarget();
    _spectrum.value = const [];
    _audioSpectrum.value = null;
    _clearAudioSpectrumPeaks();
    _invalidateDerived();
  }

  void _prepareConnectionCommand(String json) {
    // A denied switch must leave this client's actual desk and edits intact.
    if (engine.clientPolicy?.allowsSharedChanges == false) return;
    final command = jsonDecode(json);
    if (command is! Map ||
        !const {
          'connect',
          'connect_device',
          'probe',
          'probe_desk',
          'disconnect',
          'offline',
        }.contains(command['cmd'])) {
      return;
    }
    if (command['cmd'] == 'connect' || command['cmd'] == 'disconnect') {
      engine.resetSession();
    } else {
      // Invalidate edits even when identification fails before a new engine epoch.
      engine.session++;
    }
    _clearSessionValues();
    _syncControlNotes();
    notifyListeners();
  }

  Future<void> sendCommand(String json) async {
    _prepareConnectionCommand(json);
    await _command(_clientId, json);
    await pollMeters();
  }
}

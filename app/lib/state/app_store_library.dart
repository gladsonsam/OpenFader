part of 'app_store.dart';

// Local show/scene library transactions, reset reservations and saved-address acknowledgements.
// This contract exposes only state and hooks needed by other responsibilities.
// Private access stays inside the AppStore library; screens use store contracts.
abstract interface class _AppStoreLibraryContract {
  Map<String, _LibraryRequest> get _libraryRequests;
  Set<_LibraryRecall> get _libraryRecalls;
  int get _libraryGeneration;
  set _libraryGeneration(int value);
  void refreshLocalLibrary();
  void _interruptAllLibrary(String message);
  void _interruptForgetSavedMixers(String message);
  List<_LibraryQuery> get _libraryQueries;
  void _receiveLibraryRecall(Map<String, dynamic> frame);
  void _receiveLibraryResult(Map<String, dynamic> frame);
  bool _refuseLibrary(String id, String message);
  void _receiveLibraryDocument(Map<String, dynamic> frame);
  void _checkLibraryQuery(_LibraryQuery query, double now);
  void _pollLibrary(double now);
  void _receiveForgetSavedMixersResult(Map<String, dynamic> frame);
}

mixin _AppStoreLibrary on _AppStoreContext {
  // Library control traffic shares the shell poll. No page timers/pollers.
  @override
  final Map<String, _LibraryRequest> _libraryRequests = {};
  @override
  final Set<_LibraryRecall> _libraryRecalls = {};
  @override
  final List<_LibraryQuery> _libraryQueries = [];
  final Map<String, _LibraryDocumentRequest> _libraryDocuments = {};
  final Map<String, _ForgetSavedMixersRequest> _forgetSavedMixersRequests = {};
  int _libraryId = 0;
  final String _libraryClientNonce =
      '${DateTime.now().microsecondsSinceEpoch}-${identityHashCode(Object())}';
  @override
  int _libraryGeneration = 0;
  bool _libraryResetting = false;
  bool _libraryDisposed = false;
  int get libraryGeneration => _libraryGeneration;
  bool get libraryResetting => _libraryResetting;
  bool get libraryPending =>
      _libraryRequests.isNotEmpty || _libraryRecalls.isNotEmpty;
  bool get libraryActive =>
      _libraryRequests.values.any((request) => !request.done.isCompleted) ||
      _libraryRecalls.any((request) => !request.done.isCompleted);
  bool get libraryWritable =>
      engine.clientPolicy?.allowsSharedChanges != false &&
      blockedAccess.isEmpty &&
      !_libraryDisposed &&
      !_libraryResetting &&
      !libraryPending &&
      engine.localLibrary?.status == LocalLibraryHealth.ready;

  Future<LocalLibraryStatus> queryLocalLibrary() {
    if (_libraryDisposed) {
      return Future.error(StateError('The engine was closed.'));
    }
    final query = _LibraryQuery(engine.session, _nowMs() + 10000);
    _libraryQueries.add(query);
    unawaited(
        Future<void>.sync(() => _command(_clientId, Cmds.localLibraryStatus()))
            .then((_) {
      _checkLibraryQuery(query, _nowMs());
    }, onError: (Object error) {
      _checkLibraryQuery(query, _nowMs());
      _libraryQueries.remove(query);
      if (!query.done.isCompleted) {
        query.done
            .completeError(StateError('Library status unavailable. ${plainError(error)}'));
      }
    }));
    return query.done.future;
  }

  /// Whether shows and snapshots can go to a file and come back from one.
  bool get libraryInBackup =>
      libraryWritable && engine.localLibrary?.document == true;

  /// The same for the prepared shows.
  bool get preparedInBackup =>
      libraryInBackup && engine.localLibrary?.prepared == true;

  /// All shows and snapshots as one document.
  Future<Map<String, dynamic>> readLocalLibrary() {
    if (!libraryInBackup) {
      return Future.error(StateError('Shows cannot be read now.'));
    }
    final id = 'library-file-$_libraryClientNonce-${++_libraryId}';
    final request = _LibraryDocumentRequest(engine.session, _nowMs() + 15000);
    _libraryDocuments[id] = request;
    unawaited(
        Future<void>.sync(
                () => _command(_clientId, Cmds.localLibraryDocument(id)))
            .catchError((Object _) => _failLibraryDocument(id)));
    return request.done.future;
  }

  void _failLibraryDocument(String id) => _libraryDocuments
      .remove(id)
      ?.done
      .completeError(StateError('Shows could not be read.'));

  @override
  void _receiveLibraryDocument(Map<String, dynamic> frame) {
    final id = frame['request_id'], document = frame['document'];
    if (id is! String) return;
    if (document is! Map<String, dynamic>) return _failLibraryDocument(id);
    _libraryDocuments.remove(id)?.done.complete(document);
  }

  /// Adds shows and snapshots of a backup beside the present ones. Either all
  /// of them are added or nothing changes.
  Future<void> addToLocalLibrary(Map<String, dynamic> document) async {
    final status = await queryLocalLibrary();
    final done = await mutateLocalLibrary(LocalLibraryAction.import(document),
        expectedRevision: status.revision);
    if (done.committed) return;
    final result = done.result;
    throw StateError(result?.status == LocalLibraryResultStatus.rejected
        ? '${result?.error ?? 'Shows could not be added'}. Nothing was changed.'
        : done.message);
  }

  @override
  void refreshLocalLibrary() {
    unawaited(queryLocalLibrary().then((_) {}, onError: (Object _) {}));
  }

  void _interruptLibrary(_LibraryRequest request, String message) {
    if (!request.done.isCompleted) {
      request.done.complete(LocalLibraryCompletion.interrupted(message));
    }
  }

  void cancelLocalLibraryOperations(Object owner, String message) {
    for (final request in _libraryRequests.values) {
      if (identical(request.owner, owner)) _interruptLibrary(request, message);
    }
    for (final request in _libraryRecalls) {
      if (identical(request.owner, owner)) _interruptRecall(request);
    }
    // Retain dispatched requests until their explicit result. A reset cannot
    // overtake an unresolved write merely because its page stopped waiting.
  }

  bool get _recallAllowed =>
      !_libraryDisposed &&
      !_libraryResetting &&
      engine.connected &&
      engine.driver.isNotEmpty &&
      engine.syncEpoch != null &&
      engine.localLibrary?.status == LocalLibraryHealth.ready &&
      engine.localLibrary?.guardedRecall == true &&
      engine.clientPolicy?.allowsSharedChanges != false &&
      engine.clientPolicy?.allowRecall != false &&
      blockedAccess.isEmpty &&
      PrefsService.instance.loaded &&
      !PrefsService.instance.accessSaving;

  Future<LocalRecallResult> requestLocalLibraryRecall(
      LocalRecallTarget target, Object owner, bool Function() current,
      {int? fadeMs}) {
    const cancelled = LocalRecallResult.refused('Selection or access changed.');
    if (!_recallAllowed || libraryPending || !current() ||
        target.revision != engine.localLibrary?.revision ||
        (target.number == null) == (target.show == null)) {
      return Future.value(cancelled);
    }
    final request = _LibraryRecall(
        'recall-$_libraryClientNonce-${++_libraryId}', owner, _clientId,
        engine.session, engine.driver, engine.syncEpoch!, controlAccessEpoch,
        target, _nowMs() + 90000 + (fadeMs ?? 0));
    _libraryRecalls.add(request);
    notifyListeners();
    // Synchronous listeners can invalidate the reviewed target or owner.
    // Only a reservation that has never dispatched may be dropped here.
    if (request.done.isCompleted || !_recallAllowed ||
        !_recallCurrent(request) || !current() ||
        target.revision != engine.localLibrary?.revision) {
      _libraryRecalls.remove(request);
      if (!request.done.isCompleted) request.done.complete(cancelled);
      if (!_libraryDisposed) notifyListeners();
      return request.done.future;
    }
    final command = Cmds.localLibraryRecall(
        request.id, request.driver, request.epoch, target, fadeMs: fadeMs);
    request.sent = true;
    // Transport acceptance is not the engine's terminal receipt.
    unawaited(_command(request.client, command).catchError((Object error) {
      // No answer can come any more, and nothing else would end the wait.
      if (!_libraryRecalls.remove(request)) return;
      if (!request.done.isCompleted) {
        request.done.complete(error is StateError
            ? LocalRecallResult.refused(plainError(error))
            : const LocalRecallResult.unconfirmed());
      }
      if (!_libraryDisposed) notifyListeners();
    }));
    return request.done.future;
  }

  bool _recallCurrent(_LibraryRecall request) =>
      request.client == _clientId &&
      request.session == engine.session &&
      request.driver == engine.driver &&
      request.epoch == engine.syncEpoch &&
      request.access == controlAccessEpoch;

  /// A recall of another device ended half way, because the device is gone or
  /// lost its rights. These strips are left muted.
  void Function(String scene, List<int> muted)? onRecallEnded;

  bool canStopLocalRecall(Object owner) => _libraryRecalls.any((r) =>
      identical(owner, r.owner) && !r.done.isCompleted && !r.stopSent);

  void stopLocalRecall(Object owner) {
    for (final request in _libraryRecalls) {
      if (!identical(request.owner, owner) || request.done.isCompleted ||
          request.stopSent) {
        continue;
      }
      if (!request.sent) {
        _interruptRecall(request);
      } else {
        _stopRecall(request);
      }
    }
    if (!_libraryDisposed) notifyListeners();
  }

  void _stopRecall(_LibraryRecall request) {
    if (!request.sent || request.stopSent || request.client != _clientId ||
        request.session != engine.session) {
      return;
    }
    request.stopSent = true;
    // A cancellation revokes an existing request even while access changes.
    // It never proves how far that recall had progressed.
    unawaited(Future<void>.sync(() => _api.cmd(request.client, jsonEncode({
      'cmd': 'native_library_cancel',
      'request_id': request.id,
    }))).catchError((Object _) {
      if (!request.done.isCompleted) {
        request.done.complete(const LocalRecallResult.unconfirmed());
        if (!_libraryDisposed) notifyListeners();
      }
    }));
  }

  /// Ends the waiting only. The recall goes on, and the engine ends it when it
  /// has to.
  void _interruptRecall(_LibraryRecall request) {
    if (request.done.isCompleted) return;
    request.done.complete(request.sent
        ? const LocalRecallResult.unconfirmed()
        : const LocalRecallResult.refused('Recall cancelled.'));
  }

  @override
  void _receiveLibraryRecall(Map<String, dynamic> frame) {
    final request = _libraryRecalls
        .where((r) => r.id == frame['request_id'] && r.sent)
        .firstOrNull;
    if (request == null) {
      final scene = frame['scene'], missed = frame['missed'] ?? const [];
      if (frame['status'] == 'partial' &&
          frame['driver'] == engine.driver &&
          frame['epoch'] == engine.syncEpoch &&
          scene is Map &&
          scene['name'] is String &&
          missed is List) {
        onRecallEnded?.call(
            scene['name'] as String, missed.whereType<int>().toList());
      }
      return;
    }
    _checkLibraryRecall(request, _nowMs());
    final result = LocalRecallResult.fromJson(frame,
        request.id, request.driver, request.epoch, request.target);
    if (result == null) {
      _interruptRecall(request);
      return;
    }
    // A late result releases the reservation but cannot revive its caller.
    _libraryRecalls.remove(request);
    if (!request.done.isCompleted) request.done.complete(result);
    if (request.client == _clientId && request.session == engine.session) {
      engine.invalidateLocalLibraryStatus(frame['revision'] as int);
      if (engine.localLibrary == null) refreshLocalLibrary();
    }
  }

  @override
  void _interruptAllLibrary(String message) {
    for (final request in _libraryRecalls) {
      _interruptRecall(request);
    }
    for (final request in _libraryRequests.values) {
      _interruptLibrary(request, message);
    }
    for (final query in _libraryQueries) {
      if (!query.done.isCompleted) {
        query.done.completeError(StateError(message));
      }
    }
    _libraryQueries.clear();
    _libraryDocuments.keys.toList().forEach(_failLibraryDocument);
  }

  Future<LocalLibraryCompletion> mutateLocalLibrary(LocalLibraryAction action,
          {required int expectedRevision, Object? owner}) =>
      _submitLibraryMutation(action,
          expectedRevision: expectedRevision, owner: owner);

  Future<LocalLibraryCompletion> _submitLibraryMutation(
      LocalLibraryAction action,
      {required int expectedRevision,
      Object? owner,
      bool resetting = false}) {
    final status = engine.localLibrary;
    final reset = action.operation == 'reset';
    if (engine.clientPolicy?.allowsSharedChanges == false) {
      return Future.value(const LocalLibraryCompletion.notDispatched(
          'This device may not change scenes.'));
    }
    if (blockedAccess.isNotEmpty ||
        _libraryDisposed ||
        (_libraryResetting && !resetting) ||
        libraryPending ||
        status == null ||
        status.revision != expectedRevision ||
        (!reset && status.status != LocalLibraryHealth.ready)) {
      // No dispatch occurred, so this is a definite local refusal.
      return Future.value(const LocalLibraryCompletion.notDispatched(
          'Library action was not dispatched: refresh the library and review its current state.'));
    }
    final id = 'library-$_libraryClientNonce-${++_libraryId}';
    final request = _LibraryRequest(id, action, expectedRevision, status.mode,
        engine.session, owner, _nowMs() + 15000);
    _libraryRequests[id] = request;
    notifyListeners();
    // Invoke before returning: all mutations enter the engine's serialized
    // commit path in submission order, before reset can inspect the queue.
    unawaited(Future<void>.sync(() => _command(
            _clientId, Cmds.localLibraryMutate(id, expectedRevision, action)))
        .then((_) {
      _checkLibraryRequest(request, _nowMs());
    }, onError: (Object error) {
      if (!identical(_libraryRequests[id], request)) return;
      // No answer can come any more, and nothing else would end the wait.
      _libraryRequests.remove(id);
      if (!request.done.isCompleted) {
        request.done.complete(error is StateError
            ? LocalLibraryCompletion.notDispatched(plainError(error))
            : LocalLibraryCompletion.interrupted(
                'Library transport failed. ${plainError(error)}'));
      }
      if (!_libraryDisposed) notifyListeners();
    }));
    return request.done.future;
  }

  @override
  void _receiveLibraryResult(Map<String, dynamic> frame) {
    final id = frame['request_id'];
    final request = id is String ? _libraryRequests[id] : null;
    // Never correlate by list, error, or operation alone.
    if (request == null) return;
    // The awaited poll may have crossed the deadline since its initial sweep.
    // A late authoritative result can release the reservation, never revive
    // an interrupted caller (including one from an earlier session).
    _checkLibraryRequest(request, _nowMs());
    final result = LocalLibraryResult.fromJson(frame);
    if (result == null ||
        result.operation != request.action.operation ||
        result.mode != request.mode ||
        result.revision < request.revision ||
        (result.status == LocalLibraryResultStatus.committed &&
            result.revision <= request.revision)) {
      _interruptLibrary(request,
          'The engine returned an invalid or mismatched library result.');
      return;
    }
    _checkLibraryRequest(request, _nowMs());
    _libraryRequests.remove(id);
    if (!request.done.isCompleted) {
      request.done.complete(LocalLibraryCompletion.result(result));
    }
    engine.invalidateLocalLibraryStatus(result.revision);
    if (engine.localLibrary == null) refreshLocalLibrary();
  }

  /// The engine turned the request down before it began.
  @override
  bool _refuseLibrary(String id, String message) {
    final request = _libraryRequests.remove(id);
    if (request != null) {
      if (!request.done.isCompleted) {
        request.done.complete(LocalLibraryCompletion.notDispatched(message));
      }
      return true;
    }
    final recall = _libraryRecalls.where((r) => r.id == id).firstOrNull;
    if (recall != null) {
      _libraryRecalls.remove(recall);
      if (!recall.done.isCompleted) {
        recall.done.complete(LocalRecallResult.refused(message));
      }
      return true;
    }
    if (_libraryDocuments.containsKey(id)) {
      _failLibraryDocument(id);
      return true;
    }
    final forget = _forgetSavedMixersRequests[id];
    if (forget == null) return false;
    _failForgetSavedMixers(forget, message);
    return true;
  }

  void _checkLibraryRecall(_LibraryRecall request, double now) {
    if (request.done.isCompleted) return;
    // This device may not do it any more, or it takes far too long.
    final stop = request.access != controlAccessEpoch ||
        engine.clientPolicy?.allowRecall == false ||
        engine.clientPolicy?.allowsSharedChanges == false ||
        blockedAccess.isNotEmpty || now >= request.deadline;
    if (stop) _stopRecall(request);
    if (stop || _libraryDisposed || !engine.connected ||
        !_recallCurrent(request)) {
      _interruptRecall(request);
    }
  }

  void _checkLibraryRequest(_LibraryRequest request, double now) {
    if (_libraryDisposed || request.session != engine.session) {
      _interruptLibrary(
          request, 'Connection changed while awaiting the library result.');
    } else if (now >= request.deadline) {
      _interruptLibrary(
          request, 'No correlated library result arrived before the deadline.');
    }
  }

  @override
  void _checkLibraryQuery(_LibraryQuery query, double now) {
    final message = _libraryDisposed || query.session != engine.session
        ? 'Connection changed while awaiting library status.'
        : now >= query.deadline
            ? 'Library status timed out.'
            : null;
    if (message == null) return;
    _libraryQueries.remove(query);
    if (!query.done.isCompleted) query.done.completeError(StateError(message));
  }

  @override
  void _pollLibrary(double now) {
    for (final request in _libraryRecalls) {
      _checkLibraryRecall(request, now);
    }
    for (final request in _libraryRequests.values) {
      _checkLibraryRequest(request, now);
    }
    for (final query in _libraryQueries.toList()) {
      _checkLibraryQuery(query, now);
    }
    for (final MapEntry(:key, :value) in _libraryDocuments.entries.toList()) {
      if (value.session != engine.session || now >= value.deadline) {
        _failLibraryDocument(key);
      }
    }
    for (final request in _forgetSavedMixersRequests.values.toList()) {
      _checkForgetSavedMixers(request, now);
    }
  }

  /// Clears only engine-owned remembered addresses. Submission is not proof:
  /// settings may clear Flutter recents only after the exact local ack arrives.
  Future<void> forgetSavedMixers() {
    if (engine.clientPolicy?.allowsSharedChanges == false) {
      return Future.error(StateError('Saved mixers are managed on the computer.'));
    }
    if (_libraryDisposed) {
      return Future.error(StateError('The engine was closed.'));
    }
    final id = 'forget-saved-mixers-$_libraryClientNonce-${++_libraryId}';
    final request =
        _ForgetSavedMixersRequest(id, engine.session, _nowMs() + 15000);
    _forgetSavedMixersRequests[id] = request;
    unawaited(
        Future<void>.sync(() => _command(_clientId, Cmds.forgetSavedMixers(id)))
            .then((_) {
      _checkForgetSavedMixers(request, _nowMs());
    }, onError: (Object error) {
      _checkForgetSavedMixers(request, _nowMs());
      _failForgetSavedMixers(request,
          'Remembered-address clearing transport failed. ${plainError(error)} Addresses may have been cleared; the result is unconfirmed.');
    }));
    return request.done.future;
  }

  void _failForgetSavedMixers(
      _ForgetSavedMixersRequest request, String message) {
    _forgetSavedMixersRequests.remove(request.id);
    if (!request.done.isCompleted) {
      request.done.completeError(StateError(message));
    }
  }

  @override
  void _interruptForgetSavedMixers(String message) {
    for (final request in _forgetSavedMixersRequests.values.toList()) {
      _failForgetSavedMixers(request,
          '$message Remembered addresses may have been cleared; the result is unconfirmed.');
    }
  }

  void _checkForgetSavedMixers(_ForgetSavedMixersRequest request, double now) {
    if (_libraryDisposed || request.session != engine.session) {
      _failForgetSavedMixers(request,
          'Connection changed while clearing remembered addresses. Addresses may have been cleared; the result is unconfirmed.');
    } else if (now >= request.deadline) {
      _failForgetSavedMixers(request,
          'Remembered-address clearing timed out. Addresses may have been cleared; the result is unconfirmed.');
    }
  }

  @override
  void _receiveForgetSavedMixersResult(Map<String, dynamic> frame) {
    final id = frame['request_id'];
    final request = id is String ? _forgetSavedMixersRequests[id] : null;
    if (request == null) return;
    _checkForgetSavedMixers(request, _nowMs());
    if (request.done.isCompleted) return;
    final results = frame['results'];
    final error = frame['error'];
    if (frame['operation'] != 'forget_saved_mixers' ||
        results is! List ||
        results.isNotEmpty ||
        !frame.containsKey('error') ||
        (error != null && error is! String)) {
      _failForgetSavedMixers(request,
          'The engine returned an invalid remembered-address clearing result. Addresses may have been cleared; the result is unconfirmed.');
      return;
    }
    _checkForgetSavedMixers(request, _nowMs());
    if (request.done.isCompleted) return;
    if (error != null) {
      _failForgetSavedMixers(request, error as String);
      return;
    }
    _forgetSavedMixersRequests.remove(id);
    request.done.complete();
  }

  /// Blocks new writes and invalidates dialogs for the entire settings reset.
  /// Engine reset is first; no Flutter-owned data is removed on its failure.
  Future<void> resetLocalLibraryThen(
      Future<void> Function() clearAppData) async {
    if (_libraryResetting || _libraryDisposed) {
      throw StateError('A reset is unavailable or already running.');
    }
    _libraryResetting = true;
    final generation = ++_libraryGeneration;
    notifyListeners();
    var libraryCleared = false;
    try {
      final pending = _libraryRequests.values.toList();
      for (final request in pending) {
        final completion = await request.done.future;
        if (completion.result == null ||
            _libraryRequests.containsKey(request.id)) {
          throw StateError(
              'An earlier library write is still unconfirmed. Reset stopped before deleting app data.');
        }
      }
      for (final request in _libraryRecalls.toList()) {
        final result = await request.done.future;
        if (result.status != LocalRecallStatus.success ||
            _libraryRecalls.contains(request)) {
          throw StateError(
              'An earlier recall did not finish successfully. Reset stopped.');
        }
      }
      if (_libraryDisposed || generation != _libraryGeneration) {
        throw StateError('Engine attachment changed during reset.');
      }
      final status = await queryLocalLibrary();
      if (_libraryDisposed || generation != _libraryGeneration) {
        throw StateError('Engine attachment changed during reset.');
      }
      final completion = await _submitLibraryMutation(
          const LocalLibraryAction.reset(),
          expectedRevision: status.revision,
          resetting: true);
      if (!completion.committed) throw StateError(completion.message);
      libraryCleared = true;
      if (_libraryDisposed || generation != _libraryGeneration) {
        throw StateError(
            'Engine attachment changed after clearing the library.');
      }
      await clearAppData();
    } catch (error) {
      throw StateError(libraryCleared
          ? 'Partial reset: local scenes and shows were cleared, but remaining app data may be only partly removed. ${plainError(error)}'
          : 'Reset stopped before clearing other app data. ${plainError(error)}');
    } finally {
      _libraryResetting = false;
      _libraryGeneration++;
      if (!_libraryDisposed) notifyListeners();
    }
  }
}

class _LibraryRequest {
  _LibraryRequest(this.id, this.action, this.revision, this.mode, this.session,
      this.owner, this.deadline);
  final String id;
  final LocalLibraryAction action;
  final int revision;
  final LocalLibraryMode mode;
  final int session;
  final Object? owner;
  final double deadline;
  final done = Completer<LocalLibraryCompletion>();
}

class _LibraryRecall {
  _LibraryRecall(this.id, this.owner, this.client, this.session, this.driver,
      this.epoch, this.access, this.target, this.deadline);
  final String id;
  final Object owner;
  final String client;
  final int session;
  final String driver;
  final int epoch;
  final int access;
  final LocalRecallTarget target;
  final double deadline;
  bool sent = false;
  bool stopSent = false;
  final done = Completer<LocalRecallResult>();
}

class _LibraryQuery {
  _LibraryQuery(this.session, this.deadline);
  final int session;
  final double deadline;
  final done = Completer<LocalLibraryStatus>();
}

class _LibraryDocumentRequest {
  _LibraryDocumentRequest(this.session, this.deadline);
  final int session;
  final double deadline;
  final done = Completer<Map<String, dynamic>>();
}

class _ForgetSavedMixersRequest {
  _ForgetSavedMixersRequest(this.id, this.session, this.deadline);
  final String id;
  final int session;
  final double deadline;
  final done = Completer<void>();
}

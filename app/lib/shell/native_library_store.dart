import 'dart:async';

import '../core/mixer_file.dart';
import '../core/model_names.dart';
import '../core/plain_error.dart';
import '../core/native_library.dart';
import '../core/native_library_store.dart';
import '../core/native_archive_files.dart';
import '../settings/mixer_file_backups.dart';
import 'store_adapter.dart';

mixin ShellNativeLibrary on ShellStoreAdapter {
  NativeLibraryVm? _nativeLibrary;
  ({NativeLibraryVm view, Object owner, Stopwatch age, int lifetimeMs})?
      _nativeReview;
  String? _nativeStatus;
  String? _nativeNotice;
  bool _nativeBusy = false;
  bool _nativeLastConfirmed = false;
  bool get nativeLastConfirmed => _nativeLastConfirmed;
  int _nativeRun = 0;
  Object? _nativeSession;
  NativeFile? _nativeArchive;
  // Work with a mixer file takes several requests.
  bool _fileWork = false, _fileStopped = false;
  List<MixerFileBackup>? _fileBackups;
  bool get hasNativeFile => _nativeArchive != null;

  Object get _nativeOwner => (engine.session, engine.clientId,
      engine.syncEpoch, engine.driver, app.controlAccessEpoch);

  NativeLibraryVm? get nativeLibrary {
    if (_nativeSession != engine.session) return null;
    final review = _nativeReview;
    if (review != null && review.owner == _nativeOwner && nativeWritable &&
        review.age.elapsedMilliseconds < review.lifetimeMs) {
      return review.view;
    }
    return _nativeLibrary;
  }
  String? get nativeStatus => _nativeStatus;
  String? get nativeNotice => _nativeNotice;
  bool get nativeBusy => _nativeBusy || _fileWork;
  bool get nativeWritable => engine.connected && app.blockedAccess.isEmpty &&
      engine.serverNativeWriteAllowed;
  Object get nativeContext => (_nativeOwner, nativeLibrary);
  NativeEndpoint? get nativeEndpoint => isDisposed || !engine.connected
      ? null
      : (owner: _nativeOwner, driver: engine.driver, address: engine.linkIp,
          model: engine.model, name: engine.linkName);

  static const _interrupted = (
    outcome: NativeActionResult.interrupted,
    result: <String, dynamic>{},
  );
  static const _refused = (
    outcome: NativeActionResult.rejected,
    result: <String, dynamic>{},
  );

  Future<NativeActionResult> nativeAction(
    Map<String, dynamic> action,
    Object captured,
  ) async => _fileWork
      ? NativeActionResult.interrupted
      : (await _nativeStep(action, captured)).outcome;

  Future<({NativeActionResult outcome, Map<String, dynamic> result})>
  _nativeStep(
    Map<String, dynamic> action,
    Object captured, {
    Duration patience = const Duration(seconds: 20),
  }) async {
    if (isDisposed || _nativeBusy) return _interrupted;
    _nativeLastConfirmed = false;
    _nativeNotice = null;
    if (!engine.connected) {
      _nativeStatus = _nativeNotice = 'Connect to a mixer first.';
      notifyListeners();
      return _refused;
    }
    if (app.libraryActive || app.libraryResetting) {
      _nativeStatus = _nativeNotice = 'Local library is busy.';
      notifyListeners();
      return _refused;
    }
    if (nativeContext != captured) {
      _nativeStatus = _nativeNotice = 'Mixer changed. Refresh snapshots.';
      notifyListeners();
      return _refused;
    }
    final run = ++_nativeRun;
    final session = engine.session;
    final owner = _nativeOwner;
    // Start before the request. Network and processing time can only
    // shorten the review window, and no extra UI timer is needed.
    final reviewAge = action['op'] == 'review_slot' ? (Stopwatch()..start()) : null;
    final expected = nativeLibrary;
    _nativeReview = null;
    final access = app.controlAccessEpoch;
    bool current() =>
        !isDisposed &&
        run == _nativeRun &&
        engine.session == session &&
        app.controlAccessEpoch == access;
    bool stale() {
      if (current()) return false;
      if (!isDisposed && run == _nativeRun) cancelNativeAction();
      return true;
    }

    _nativeBusy = true;
    _nativeStatus = 'Waiting for mixer…';
    notifyListeners();
    final result = await app.requestNativeLibrary(
      this,
      action,
      expected,
      patience: patience,
    );
    if (stale()) return _interrupted;
    if (result['status'] == 'confirmed') {
      try {
        _nativeArchive ??= await NativeArchiveFiles.latest();
      } catch (error) {
        result['message'] =
            '${result['message']} An earlier show file could not be read. ${plainError(error)}';
      }
      if (stale()) return _interrupted;
      final raw = result['file_bytes'] ??
          (action['op'] == 'inspect_file' ? action['bytes'] : null);
      if (raw is List) {
        try {
          final file = await NativeArchiveFiles.preserve(raw, current);
          if (stale()) return _interrupted;
          _nativeArchive = file;
          result['message'] =
              '${result['message']} Save file copy puts the show in a file.';
        } catch (error) {
          result['status'] = 'rejected';
          result['message'] = 'The show file could not be saved on this device. ${plainError(error)}';
        }
      }
      final index = result['file_index'];
      if (index is Map && index['slots'] is List) {
        result['message'] =
            '${result['message']} ${(index['slots'] as List).length} snapshots in the show.';
      }
    }
    if (isDisposed || run != _nativeRun) return _interrupted;
    if (owner != _nativeOwner) {
      cancelNativeAction();
      return _interrupted;
    }
    _nativeBusy = false;
    _nativeLastConfirmed = result['status'] == 'confirmed';
    _nativeStatus = result['message']?.toString();
    _nativeNotice = switch (result['status']) {
      'confirmed' => null,
      'uncertain' => 'Unconfirmed · refresh',
      'rejected' when action['slot'] is int && nativeLibrary?.readOnlyRefresh == true =>
        'Refresh snapshots',
      'rejected' => 'Unavailable · see details',
      _ => 'Check details',
    };
    // Discard stale receipts. An uncertain operation invalidates the dialog
    // guard instead of encouraging a blind repeat or optimistic slot update.
    final review = action['op'] == 'review_slot' ? result['slot_review'] : null;
    final next = owner == _nativeOwner &&
            result['status'] == 'confirmed' &&
            (action['op'] != 'review_slot' ||
                (review is Map && review['slot'] == action['slot']))
        ? NativeLibraryVm.parse(result['inventory'], slotReview: review)
        : null;
    _nativeLibrary = next?.inventoryOnly;
    if (next != null && reviewAge != null && next.reviewLifetimeMs != null) {
      _nativeReview = (view: next, owner: owner, age: reviewAge,
          lifetimeMs: next.reviewLifetimeMs!);
    }
    _nativeSession = session;
    if (_nativeLastConfirmed && result['inventory'] != null &&
        _nativeLibrary == null) {
      _nativeLastConfirmed = false;
      _nativeNotice = 'Refresh snapshots';
      _nativeStatus = 'The mixer returned an incomplete snapshot list.';
    }
    final receipt = switch (result['status']) {
      'confirmed' when _nativeLastConfirmed => NativeActionResult.confirmed,
      'rejected' => NativeActionResult.rejected,
      _ => NativeActionResult.uncertain,
    };
    notifyListeners();
    return (outcome: receipt, result: result);
  }

  MixerIdentity? get _mixer => switch (nativeEndpoint) {
    null => null,
    final at => (
      driver: at.driver,
      address: at.address,
      model: at.model,
      name: at.name,
    ),
  };

  MixerIdentity writableMixer() {
    final mixer = _mixer;
    if (mixer == null) throw StateError('Connect to a mixer first.');
    if (!nativeWritable) {
      throw StateError('This device may not change the whole mixer.');
    }
    return mixer;
  }

  Future<T> _withFile<T>(Future<T> Function() work) async {
    if (isDisposed || nativeBusy) throw StateError('Wait until this is done.');
    _fileWork = true;
    _fileStopped = false;
    notifyListeners();
    try {
      return await work();
    } finally {
      _fileWork = false;
      if (!isDisposed) notifyListeners();
    }
  }

  Future<({NativeActionResult outcome, Map<String, dynamic> result})> _fileStep(
    Map<String, dynamic> action, {
    Duration patience = const Duration(seconds: 20),
  }) async => _fileStopped || isDisposed
      ? _interrupted
      : await _nativeStep(action, nativeContext, patience: patience);

  /// What the mixer offers for files. A reconnect and an import both ask for
  /// its list to be read again first.
  Future<NativeArchiveDescriptor> _fileOffer() async {
    NativeArchiveDescriptor? offer() => switch (nativeLibrary) {
      final view? when view.connected && view.complete => view.archive,
      _ => null,
    };
    if (offer() case final ready?) return ready;
    for (final op in const ['inspect', 'refresh']) {
      if ((await _fileStep({'op': op})).outcome !=
          NativeActionResult.confirmed) {
        throw StateError('The list could not be read from the mixer. Try again.');
      }
    }
    return offer() ??
        (throw StateError('This mixer does not offer files.'));
  }

  /// Shows the list again after work that made it out of date. Does nothing
  /// when the work was stopped.
  Future<void> _fileListAgain() async {
    try {
      await _fileOffer();
    } on StateError {
      // The panel says that it has to be refreshed.
    }
  }

  Future<String?> exportMixerFile(NativeArchiveKind kind, {int? slot}) async {
    final mixer = writableMixer();
    final document = await _withFile(() async {
      final offer = await _fileOffer();
      final (:outcome, :result) = await _fileStep({
        'op': offer.exportOp,
        'kind': kind.id,
        'slot': ?slot,
      });
      final document = result['archive'];
      if (outcome == NativeActionResult.confirmed &&
          document is Map<String, dynamic>) {
        return document;
      }
      await _fileListAgain();
      throw StateError(
        outcome == NativeActionResult.interrupted
            ? 'Stopped. Nothing was saved.'
            : 'The mixer did not send all settings. Nothing was saved. Try again.',
      );
    });
    final now = DateTime.now().toString();
    return MixerFile.save(
      document,
      '${mixer.name.trim().isEmpty ? ModelNames.of(mixer.model) : mixer.name} '
      '${kind.label}${slot == null ? '' : ' $slot'} '
      '${now.substring(0, 10)} ${now.substring(11, 16).replaceAll(':', '.')}',
    );
  }

  Future<PickedMixerFile?> pickMixerFile() async {
    final mixer = writableMixer();
    final file = await MixerFile.pick();
    return file == null
        ? null
        : (name: file.name, mixer: mixer, document: file.document);
  }

  Future<String> importMixerFile(PickedMixerFile file) async => _importFile(
    file.document,
    file.mixer,
    file: file.name,
    done: 'File imported',
  );

  Future<String> putBackMixerFile(
    MixerFileBackup backup,
    MixerIdentity mixer,
  ) async => _importFile(
    backup.document,
    mixer,
    done: 'Settings put back',
  );

  List<MixerFileBackup> get mixerFileBackups {
    final all = _fileBackups;
    if (all == null) {
      _fileBackups = const [];
      unawaited(
        MixerFileBackups.load().then(_showBackups, onError: (Object _) {}),
      );
      return const [];
    }
    return [
      for (final backup in all)
        if (backup.driver == engine.driver && backup.model == engine.model)
          backup,
    ];
  }

  void _showBackups(List<MixerFileBackup> all) {
    if (isDisposed) return;
    _fileBackups = all;
    notifyListeners();
  }

  Future<void> _forgetBackup(String id) async {
    try {
      _showBackups(await MixerFileBackups.remove(id));
    } catch (_) {
      // It holds what the mixer still has.
    }
  }

  Future<String> _importFile(
    Map<String, dynamic> document,
    MixerIdentity mixer, {
    String? file,
    required String done,
  }) => _withFile(() async {
    void sameMixer() {
      if (writableMixer() != mixer) {
        throw StateError('This is another mixer now. Nothing was changed.');
      }
    }

    const stopped = 'Stopped. Nothing was changed.';
    sameMixer();
    final offer = await _fileOffer();
    final kind = offer.kinds
        .where((kind) => kind.id == document['kind'] && kind.slotMin == null)
        .firstOrNull;
    if (kind == null) throw StateError('This file is not for this mixer.');

    // Kept here before the first write, so that it is still there when the
    // connection or the app ends in the middle.
    final before = await _fileStep({'op': offer.exportOp, 'kind': kind.id});
    final present = before.result['archive'];
    if (before.outcome != NativeActionResult.confirmed ||
        present is! Map<String, dynamic> ||
        present['kind'] is! String) {
      await _fileListAgain();
      throw StateError(
        before.outcome == NativeActionResult.interrupted
            ? stopped
            : 'The present settings could not be read. Nothing was changed. Try again.',
      );
    }
    final now = DateTime.now();
    final backup = MixerFileBackup(
      id: '${now.microsecondsSinceEpoch}',
      driver: mixer.driver,
      model: mixer.model,
      mixer: mixer.name.trim().isEmpty ? ModelNames.of(mixer.model) : mixer.name,
      file: file,
      savedAt: now.millisecondsSinceEpoch,
      document: present,
    );
    try {
      _showBackups(await MixerFileBackups.keep(backup));
    } catch (_) {
      throw StateError(
        'The present settings could not be kept. Nothing was changed. '
        'Check the free space on this device.',
      );
    }
    try {
      if (_fileStopped) throw StateError(stopped);
      sameMixer();
    } on StateError {
      await _forgetBackup(backup.id);
      rethrow;
    }

    final (:outcome, :result) = await _fileStep(
      {'op': offer.importOp, 'archive': document},
      patience: const Duration(seconds: 90),
    );
    if (outcome == NativeActionResult.rejected) {
      // It was refused before the first write.
      await _forgetBackup(backup.id);
      await _fileListAgain();
      throw StateError(
        'The mixer did not take this file. Nothing was changed. Try again.',
      );
    }
    // Read by the import itself, right before it wrote.
    final replaced = result['backup'];
    if (replaced is Map<String, dynamic> && replaced['kind'] is String) {
      try {
        _showBackups(await MixerFileBackups.keep(backup.holding(replaced)));
      } catch (_) {
        // The one from a moment before is kept.
      }
    }
    await _fileListAgain();
    if (outcome != NativeActionResult.confirmed) {
      throw StateError(
        'The mixer did not confirm all of it. Check it, or put back what was '
        'there before.',
      );
    }
    return done;
  });

  Future<void> importNativeFile() async {
    final captured = nativeContext;
    try {
      final bytes = await NativeArchiveFiles.pick();
      if (bytes == null || isDisposed) return;
      await nativeAction({
        'op': 'inspect_file',
        'bytes': bytes.toList(),
      }, captured);
    } catch (error) {
      if (isDisposed) return;
      _nativeLastConfirmed = false;
      _nativeNotice = 'Import failed';
      _nativeStatus = 'The file could not be opened. ${plainError(error)}';
      notifyListeners();
    }
  }

  Future<void> exportNativeFile() async {
    final file = _nativeArchive;
    if (file == null || nativeBusy || isDisposed) return;
    try {
      if (!await NativeArchiveFiles.save(file) || isDisposed) return;
      _nativeStatus =
          'The show file was saved. An exact restore is not confirmed.';
    } catch (error) {
      if (isDisposed) return;
      _nativeLastConfirmed = false;
      _nativeNotice = 'Export failed';
      _nativeStatus = plainError(error);
    }
    notifyListeners();
  }

  void cancelNativeAction() {
    _nativeRun++;
    _fileStopped = true;
    app.cancelNativeLibrary(this);
    _nativeLastConfirmed = false;
    _nativeBusy = false;
    _nativeLibrary = null;
    _nativeReview = null;
    _nativeNotice = 'Cancelled · refresh';
    _nativeStatus =
        'Stopped waiting. The mixer may already have changed. Refresh the list.';
    if (!isDisposed) notifyListeners();
  }

  @override
  void dispose() {
    _nativeRun++;
    _fileStopped = true;
    app.cancelNativeLibrary(this);
    super.dispose();
  }
}

import 'dart:io';

import '../core/plain_error.dart';
import '../core/native_library.dart';
import '../core/native_library_store.dart';
import '../core/native_archive_files.dart';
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
  File? _nativeArchive;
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
  bool get nativeBusy => _nativeBusy;
  bool get nativeWritable => engine.connected && app.blockedAccess.isEmpty &&
      engine.serverNativeWriteAllowed;
  Object get nativeContext => (_nativeOwner, nativeLibrary);
  NativeEndpoint? get nativeEndpoint => isDisposed || !engine.connected
      ? null
      : (owner: _nativeOwner, driver: engine.driver, address: engine.linkIp,
          model: engine.model, name: engine.linkName);

  Future<NativeActionResult> nativeAction(
    Map<String, dynamic> action,
    Object captured,
  ) async {
    if (isDisposed || _nativeBusy) return NativeActionResult.interrupted;
    _nativeLastConfirmed = false;
    _nativeNotice = null;
    if (!engine.connected) {
      _nativeStatus = _nativeNotice = 'Connect to a mixer first.';
      notifyListeners();
      return NativeActionResult.rejected;
    }
    if (app.libraryActive || app.libraryResetting) {
      _nativeStatus = _nativeNotice = 'Local library is busy.';
      notifyListeners();
      return NativeActionResult.rejected;
    }
    if (nativeContext != captured) {
      _nativeStatus = _nativeNotice = 'Mixer changed. Refresh snapshots.';
      notifyListeners();
      return NativeActionResult.rejected;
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
    final result = await app.requestNativeLibrary(this, action, expected);
    if (stale()) return NativeActionResult.interrupted;
    if (result['status'] == 'confirmed') {
      try {
        _nativeArchive ??= await NativeArchiveFiles.latest();
      } catch (error) {
        result['message'] =
            '${result['message']} Preserved ZIP discovery failed. ${plainError(error)}';
      }
      if (stale()) return NativeActionResult.interrupted;
      final raw = result['file_bytes'] ??
          (action['op'] == 'inspect_file' ? action['bytes'] : null);
      if (raw is List) {
        try {
          final file = await NativeArchiveFiles.preserve(raw, current);
          if (stale()) return NativeActionResult.interrupted;
          _nativeArchive = file;
          result['message'] =
              '${result['message']} Original ZIP saved on this device; use Export preserved ZIP to share it.';
        } catch (error) {
          result['status'] = 'rejected';
          result['message'] = 'Native file persistence unconfirmed. ${plainError(error)}';
        }
      }
      final index = result['file_index'];
      if (index is Map && index['slots'] is List) {
        result['message'] =
            '${result['message']} ${(index['slots'] as List).length} stored snapshots; current edits unverified.';
      }
    }
    if (isDisposed || run != _nativeRun) return NativeActionResult.interrupted;
    if (owner != _nativeOwner) {
      cancelNativeAction();
      return NativeActionResult.interrupted;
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
    return receipt;
  }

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
      _nativeStatus = 'Native file import failed. ${plainError(error)}';
      notifyListeners();
    }
  }

  Future<void> exportNativeFile() async {
    final file = _nativeArchive;
    if (file == null || _nativeBusy || isDisposed) return;
    try {
      await NativeArchiveFiles.share(file);
      if (isDisposed) return;
      _nativeStatus =
          'Original native ZIP exported. Exact restoration remains unverified.';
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
    app.cancelNativeLibrary(this);
    _nativeLastConfirmed = false;
    _nativeBusy = false;
    _nativeLibrary = null;
    _nativeReview = null;
    _nativeNotice = 'Cancelled · refresh';
    _nativeStatus =
        'Cancelled waiting. The mixer may already have changed. Inspect again.';
    if (!isDisposed) notifyListeners();
  }

  @override
  void dispose() {
    _nativeRun++;
    app.cancelNativeLibrary(this);
    super.dispose();
  }
}

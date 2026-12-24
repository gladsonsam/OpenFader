part of 'app_store.dart';

abstract interface class _AppStoreMixDraftContract implements MixDraftStore {
  void _receiveMixDraft(Map<String, dynamic> frame);
  void _pollMixDraft();
  void _interruptMixDraft();
  void _draftVisibilityChanged(bool foreground);
  bool _mixDraftCommandAllowed(Map command);
}

typedef _DraftOwner = ({
  String driver,
  String client,
  String writer,
  String model,
  String address,
  String deskName,
  int scaleBits,
  int session,
  int epoch,
  int access,
  int? host,
  int intervals,
});

class _DraftCall {
  final _DraftOwner owner;
  final String id, operation, payload;
  final int started;
  final MixDraft? draft;
  final MixDraftReview? review;
  final Set<String> selected;
  final done = Completer<void>();
  bool stopped = false;
  _DraftCall(
    this.owner,
    this.id,
    this.operation,
    this.payload,
    this.started,
    this.draft,
    this.review,
    this.selected,
  );
  bool get writing => operation == 'apply';
  int get until => started + (writing ? 25000 : 14000);
}

/// The local document survives an interruption. Its authority and every
/// reviewed selection end with the original client, access or connection.
mixin _AppStoreMixDrafts
    on
        _AppStoreContext,
        _AppStoreMixCopy,
        _AppStoreStrips,
        _AppStoreLayerActions {
  final _draftView = ValueNotifier(const MixDraftState());
  final _draftClock = Stopwatch()..start();
  final _lateDrafts = <String, _DraftCall>{};
  int _draftSequence = 0, _draftPermitUntil = 0;
  _DraftOwner? _draftBinding, _gridBinding;
  MixDraftGrid? _draftGrid;
  MixDraft? _document;
  List<MixDraftInput> _blockedDraftRows = const [];
  MixDraftReview? _comparison;
  MixDraftProgress? _outcome;
  _DraftCall? _draftCall;
  Set<String> _picked = const {};
  String? _draftMessage;
  bool _draftDisposed = false;
  MixDraftRebase? _rebase;
  MixDraftStorage? _draftStorage;
  Future<void>? _openingDraft;
  bool _draftSaving = false;
  int _saveRevision = 0;
  String? _draftStorageError;

  void _openLocalDraft() {
    // Only engines entrusted with local documents can see the saved copy.
    // A remote or simulated client has no persistent account provenance.
    if (_api is! LocalSceneFileEngine || _api is RemoteClientEngine) return;
    final storage = _draftStorage = MixDraftStorage();
    _openingDraft = _restoreDraft(storage);
  }

  Future<void> _restoreDraft(MixDraftStorage storage) async {
    try {
      final draft = await storage.load();
      if (_draftDisposed || draft == null || _document != null) return;
      _document = draft;
      _draftMessage = null;
    } catch (_) {
      _draftStorageError = 'Could not open saved draft';
    } finally {
      _openingDraft = null;
      _showDraft();
    }
  }

  void _saveDraft({MixDraft? discarded}) {
    final storage = _draftStorage;
    if (storage == null) return;
    final revision = ++_saveRevision;
    _draftSaving = true;
    unawaited(
      storage
          .save(_document)
          .then<void>(
            (_) {
              if (_draftDisposed || revision != _saveRevision) return;
              _draftSaving = false;
              _draftStorageError = null;
              _showDraft();
            },
            onError: (Object _) {
              if (_draftDisposed || revision != _saveRevision) return;
              _draftSaving = false;
              if (discarded != null && _document == null) {
                _document = discarded;
                _draftMessage = null;
              }
              _draftStorageError = discarded == null
                  ? 'Draft not saved'
                  : 'Could not discard draft';
              _showDraft();
            },
          ),
    );
  }

  /// For a reset of the app.
  Future<void> clearMixDraft() async {
    _releaseDraftReview();
    _draftBinding = null;
    _document = null;
    _saveRevision++;
    _draftSaving = false;
    await _draftStorage?.clear();
    _draftStorageError = null;
    _showDraft();
  }

  bool _canRebase(_DraftOwner? owner, MixDraft? draft) {
    final grid = _draftGrid;
    return _draftStorage != null &&
        _draftReady(owner) &&
        _draftBinding == null &&
        grid != null &&
        draft != null &&
        draft.compatibleWith(grid) &&
        _mayCompare(draft);
  }

  @override
  Future<void> previewMixDraftRebase() async {
    final owner = _draftOwner;
    if (_draftCall != null || owner == null || !_canRebase(owner, _document)) {
      return;
    }
    _releaseDraftReview();
    await _askDraft(owner, 'rebase');
  }

  @override
  void acceptMixDraftRebase(MixDraftRebase preview) {
    final owner = _draftOwner, draft = _document;
    if (_draftCall != null ||
        owner == null ||
        draft == null ||
        !identical(_rebase, preview) ||
        !_canRebase(owner, draft)) {
      return;
    }
    final fresh = preview.accept(draft);
    if (fresh == null) return;
    _releaseDraftReview();
    _document = fresh;
    _draftBinding = owner;
    _outcome = null;
    _draftMessage = fresh.changes == 0 ? 'Already matched' : null;
    _saveDraft();
    _showDraft();
  }

  @override
  ValueListenable<MixDraftState> get mixDraft => _draftView;

  @override
  String placeOf(String key) => engine.placeOfKey(key);

  int? get _draftHost => switch (_api) {
    final SessionEngineApi api => api.polledSession,
    _ => null,
  };

  bool _sameDraftHost(_DraftOwner owner) =>
      owner.host == _draftHost &&
      owner.client == _clientId &&
      owner.writer == engine.clientId &&
      owner.driver == engine.driver &&
      owner.epoch == engine.syncEpoch &&
      owner.session == engine.session &&
      owner.address == engine.linkIp &&
      owner.model == engine.model;

  _DraftOwner? get _draftOwner {
    final prefs = PrefsService.instance;
    final epoch = engine.syncEpoch,
        grid = FaderQuantization.forDrafts(engine.parameterMetadata['fader']);
    if (_draftDisposed ||
        !engine.connected ||
        !engine.capsReady ||
        engine.linkState != 'connected' ||
        _transportError.isNotEmpty ||
        _clientId.isEmpty ||
        engine.clientId.isEmpty ||
        epoch == null ||
        engine.model.isEmpty ||
        engine.linkIp.isEmpty ||
        !prefs.loaded ||
        prefs.accessSaving ||
        engine.clientPolicy?.allowsSharedChanges == false ||
        !accessTargetAllowed('main') ||
        grid == null ||
        lawForDriver(engine.driver) == null) {
      return null;
    }
    return (
      driver: engine.driver,
      client: _clientId,
      writer: engine.clientId,
      model: engine.model,
      address: engine.linkIp,
      deskName: engine.linkName,
      scaleBits: grid.truncateScaleBits,
      session: engine.session,
      epoch: epoch,
      access: controlAccessEpoch,
      host: _draftHost,
      intervals: grid.intervals,
    );
  }

  List<String> get _draftInputs => [
    for (final strip in engine.strips)
      if (_presetFamily(strip.ch)?['kind'] == 'in') strip.key,
  ];

  bool get _draftEditable {
    final prefs = PrefsService.instance;
    return !_draftDisposed &&
        _monitorForeground &&
        _draftCall == null &&
        _document != null &&
        prefs.loaded &&
        !prefs.accessSaving &&
        (!engine.connected ||
            engine.clientPolicy?.allowsSharedChanges != false) &&
        accessTargetAllowed('main');
  }

  bool _draftReady(_DraftOwner? owner) =>
      owner != null &&
      owner == _gridBinding &&
      _draftGrid != null &&
      _monitorForeground;

  bool _draftAttached(_DraftOwner? owner) =>
      _draftReady(owner) &&
      _document?.captureId.isNotEmpty == true &&
      owner == _draftBinding;

  bool _mayCompare(MixDraft draft) =>
      draft.changes > 0 &&
      draft.rows
          .where((r) => r.changed)
          .every(
            (r) =>
                accessTargetAllowed(r.key) &&
                (!r.muteChanged ||
                    accessFamilyAllowed(AccessFamily.channelMute)) &&
                (!r.levelChanged ||
                    engine.clientPolicy?.allowsFader(
                          r.tick! / draft.intervals,
                        ) !=
                        false),
          );

  bool _draftScopeCurrent(MixDraftReview review, {bool applying = false}) {
    final draft = review.draft;
    if (!identical(draft, _document) ||
        !_draftAttached(_draftOwner) ||
        !_mayCompare(draft) ||
        review.reviewId == null ||
        !applying && _draftClock.elapsedMilliseconds >= _draftPermitUntil) {
      return false;
    }
    for (final row in draft.rows.where(
      (r) => review.selectable.contains(r.key),
    )) {
      final strip = engine.strips.where((s) => s.key == row.key).singleOrNull;
      if (strip == null ||
          _presetFamily(strip.ch)?['kind'] != 'in' ||
          !_layerIdentityMatches(strip, row.name, row.source) ||
          _presetEditingBlocked(strip.ch, 'link') ||
          _maps.pending.keys.any((key) => ps.splitKey(key)?.ch == strip.ch) ||
          row.levelChanged && !_layerInputAvailable(strip, LayerField.fader) ||
          row.muteChanged && !_layerInputAvailable(strip, LayerField.mute)) {
        return false;
      }
      if (!applying &&
          (!draft.grid.shows(strip.fader, row.originalTick!) ||
              strip.muted != row.originalMuted)) {
        return false;
      }
    }
    return true;
  }

  void _showDraft() {
    if (_draftDisposed) return;
    final owner = _draftOwner, draft = _document, review = _comparison;
    final idle = _draftCall == null && _openingDraft == null,
        edit = _draftEditable;
    final attached = _draftAttached(owner);
    _draftView.value = MixDraftState(
      draft: draft,
      review: review,
      rebase: _rebase,
      saving: _draftSaving,
      storageError: _draftStorageError,
      canRebase: idle && _canRebase(owner, draft),
      progress: _outcome,
      selected: _picked,
      noInput: {
        for (final strip in engine.strips)
          if (!engine.hasConnector(strip.ch)) strip.key,
      },
      blockedRows: _blockedDraftRows,
      message: _draftMessage,
      busy: !idle,
      applying: _draftCall?.writing == true,
      canEdit: edit,
      canEditMute: edit && accessFamilyAllowed(AccessFamily.channelMute),
      canPull: idle && _draftReady(owner),
      attached: attached,
      canCompare: idle && attached && draft != null && _mayCompare(draft),
      canApply:
          idle &&
          _picked.isNotEmpty &&
          review != null &&
          review.selectable.containsAll(_picked) &&
          _draftScopeCurrent(review),
    );
  }

  @override
  Future<void> inspectMixDraft() async {
    if (_openingDraft != null) await _openingDraft;
    if (_draftDisposed || _draftCall != null) return;
    final owner = _draftOwner;
    if (owner == null || !_monitorForeground) {
      _draftMessage = _document == null ? 'Drafts unavailable' : null;
      _showDraft();
      return;
    }
    if (_gridBinding == owner && _draftGrid != null) {
      _showDraft();
      return;
    }
    await _askDraft(owner, 'capabilities');
  }

  @override
  Future<void> pullMixDraft({bool replace = false}) async {
    final owner = _draftOwner;
    if (_openingDraft != null ||
        _draftCall != null ||
        owner == null ||
        !_draftReady(owner)) {
      return;
    }
    if (!replace && (_document?.changes ?? 0) > 0) {
      _draftMessage = 'Unsaved edits';
      _showDraft();
      return;
    }
    _releaseDraftReview();
    await _askDraft(owner, 'pull');
  }

  void _editDraft(String key, {int? tick, bool? muted, bool reset = false}) {
    final draft = _document;
    if (!_draftEditable ||
        draft == null ||
        !reset &&
            (!accessTargetAllowed(key) ||
                muted != null &&
                    !accessFamilyAllowed(AccessFamily.channelMute))) {
      return;
    }
    final next = draft.edit(key, tick: tick, muted: muted, reset: reset);
    if (identical(draft, next)) return;
    _releaseDraftReview();
    _document = next;
    _saveDraft();
    _draftMessage = null;
    _outcome = null;
    _showDraft();
  }

  @override
  void editMixDraftFader(String key, int tick) => _editDraft(key, tick: tick);
  @override
  void editMixDraftMute(String key, bool muted) =>
      _editDraft(key, muted: muted);
  @override
  void resetMixDraftInput(String key) => _editDraft(key, reset: true);

  @override
  Future<void> compareMixDraft() async {
    final owner = _draftOwner, draft = _document;
    if (_draftCall != null ||
        draft == null ||
        owner == null ||
        !_draftAttached(owner) ||
        !_mayCompare(draft)) {
      return;
    }
    _releaseDraftReview();
    await _askDraft(owner, 'compare');
  }

  @override
  void selectMixDraftInput(String key, bool selected) {
    final review = _comparison;
    if (review == null ||
        _draftCall != null ||
        !review.selectable.contains(key) ||
        !_draftScopeCurrent(review)) {
      return;
    }
    final keys = {..._picked};
    if (selected) {
      keys.add(key);
    } else {
      keys.remove(key);
    }
    _picked = Set.unmodifiable(keys);
    _showDraft();
  }

  @override
  Future<void> applyMixDraft(MixDraftReview review) async {
    final owner = _draftOwner;
    if (!identical(review, _comparison) ||
        owner == null ||
        _draftCall != null ||
        !_draftScopeCurrent(review) ||
        _picked.isEmpty ||
        !review.selectable.containsAll(_picked)) {
      return;
    }
    await _askDraft(owner, 'apply');
  }

  String _draftId() =>
      'draft-${++_draftSequence}-${_draftClock.elapsedMicroseconds}';

  Future<void> _askDraft(_DraftOwner owner, String operation) {
    final id = _draftId(), draft = _document, review = _comparison;
    final payload = jsonEncode({
      'cmd': 'mix_draft',
      'request_id': id,
      'driver': owner.driver,
      'epoch': owner.epoch,
      'operation': operation,
      if (operation == 'rebase') 'rebase': draft!.rebaseReference(),
      if (operation == 'compare' || operation == 'apply')
        'capture_id': draft!.captureId,
      if (operation == 'compare') 'edits': draft!.edits(),
      if (operation == 'apply') ...{
        'review_id': review!.reviewId,
        'selection': review.selection(_picked),
      },
    });
    final request = _DraftCall(
      owner,
      id,
      operation,
      payload,
      _draftClock.elapsedMilliseconds,
      draft,
      review,
      _picked,
    );
    _draftCall = request;
    _blockedDraftRows = const [];
    _draftMessage = null;
    _outcome = null;
    _showDraft();
    unawaited(
      _command(owner.client, payload).catchError((Object _) {
        if (identical(_draftCall, request)) _failDraft(request);
      }),
    );
    return request.done.future;
  }

  @override
  bool _mixDraftCommandAllowed(Map command) {
    final request = _draftCall, draft = _document, review = _comparison;
    if (request == null ||
        request.stopped ||
        request.owner != _draftOwner ||
        !_monitorForeground ||
        request.payload != jsonEncode(command) ||
        _draftClock.elapsedMilliseconds >= request.until ||
        !identical(draft, request.draft)) {
      return false;
    }
    return switch (request.operation) {
      'capabilities' => true,
      'pull' => _draftReady(request.owner),
      'rebase' => _canRebase(request.owner, draft),
      'compare' =>
        draft != null && _draftAttached(request.owner) && _mayCompare(draft),
      'apply' =>
        review != null &&
            identical(review, request.review) &&
            identical(request.selected, _picked) &&
            _picked.isNotEmpty &&
            review.selectable.containsAll(_picked) &&
            _draftScopeCurrent(review),
      _ => false,
    };
  }

  // Stop carries only the exact prior authority. A local access revocation
  // must still be able to cancel work on the original transport.
  void _stopDraft(_DraftOwner owner, String capture, String review) {
    if (!_sameDraftHost(owner)) return;
    unawaited(
      _api
          .cmd(
            owner.client,
            jsonEncode({
              'cmd': 'mix_draft',
              'request_id': _draftId(),
              'driver': owner.driver,
              'epoch': owner.epoch,
              'operation': 'cancel',
              'capture_id': capture,
              'review_id': review,
            }),
          )
          .catchError((Object _) {}),
    );
  }

  void _stopDraftCall(_DraftCall request) {
    if (!request.writing || request.stopped) return;
    request.stopped = true;
    _stopDraft(
      request.owner,
      request.draft!.captureId,
      request.review!.reviewId!,
    );
  }

  void _releaseDraftReview({bool cancel = true}) {
    _rebase = null;
    final owner = _draftBinding, review = _comparison;
    _comparison = null;
    _picked = const {};
    _draftPermitUntil = 0;
    if (cancel && owner != null && review?.reviewId != null) {
      _stopDraft(owner, review!.draft.captureId, review.reviewId!);
    }
  }

  @override
  void _draftVisibilityChanged(bool foreground) {
    if (foreground) {
      _showDraft();
    } else {
      cancelMixDraft();
    }
  }

  @override
  void cancelMixDraft() {
    if (_draftDisposed) return;
    final request = _draftCall;
    if (request != null) {
      if (request.writing) {
        _stopDraftCall(request);
        _draftMessage = 'Stopping…';
      } else {
        _forgetRead(request);
      }
    }
    _releaseDraftReview(cancel: request?.writing != true);
    _showDraft();
  }

  @override
  void discardMixDraft() {
    if (_draftDisposed || _draftCall != null) return;
    _releaseDraftReview();
    _draftBinding = null;
    final discarded = _document;
    _document = null;
    if (discarded != null) _saveDraft(discarded: discarded);
    _blockedDraftRows = const [];
    _outcome = null;
    _draftMessage = null;
    _showDraft();
  }

  void _finishDraft(_DraftCall request) {
    if (!identical(_draftCall, request)) return;
    _draftCall = null;
    request.done.complete();
  }

  void _forgetRead(_DraftCall request) {
    if (request.operation == 'compare' && !_draftDisposed) {
      if (_lateDrafts.length >= 8) _lateDrafts.remove(_lateDrafts.keys.first);
      _lateDrafts[request.id] = request;
    }
    _finishDraft(request);
  }

  void _failDraft(_DraftCall request) {
    if (request.writing) {
      _stopDraftCall(request);
      _releaseDraftReview(cancel: false);
      _outcome = MixDraftProgress.uncertain;
      _draftMessage = 'Check mixer';
      _finishDraft(request);
    } else {
      _draftMessage = 'Mixer unavailable';
      _forgetRead(request);
    }
    _showDraft();
  }

  void _cancelReturnedReview(_DraftCall request, Object? result) {
    if (request.operation != 'compare' ||
        result is! Map ||
        result['capture_id'] != request.draft?.captureId) {
      return;
    }
    final token = result['review_id'];
    if (token is String && token.isNotEmpty && token.length <= 128) {
      _stopDraft(request.owner, request.draft!.captureId, token);
    }
  }

  @override
  void _receiveMixDraft(Map<String, dynamic> frame) {
    final id = frame['request_id'];
    final request = _lateDrafts[id] ?? _draftCall;
    if (_draftDisposed ||
        request == null ||
        id != request.id ||
        frame['driver'] != request.owner.driver ||
        frame['epoch'] is! int ||
        frame['epoch'] != request.owner.epoch ||
        frame['operation'] != request.operation) {
      return;
    }
    final result = frame['result'];
    final late = _lateDrafts.remove(id) != null;
    if (late ||
        result is! Map<String, dynamic> ||
        request.owner != _draftOwner ||
        _draftClock.elapsedMilliseconds >= request.until) {
      if (!late) _failDraft(request);
      _lateDrafts.remove(request.id);
      _cancelReturnedReview(request, result);
      return;
    }
    _finishDraft(request);
    _draftMessage = null;
    switch (request.operation) {
      case 'capabilities':
        _draftGrid = MixDraftGrid.read(
          result,
          request.owner.driver,
          engine.parameterMetadata['fader'],
          _draftInputs,
          request.owner.model,
        );
        _gridBinding = _draftGrid == null ? null : request.owner;
        if (_draftGrid == null && _document == null) {
          _draftMessage = 'Drafts unavailable';
        }
      case 'pull':
        final grid = _draftGrid;
        final next = grid == null ? null : MixDraft.read(result, grid);
        if (next != null && _draftReady(request.owner)) {
          _document = next;
          _draftBinding = request.owner;
          _saveDraft();
        } else {
          if (grid != null) {
            _blockedDraftRows = MixDraft.unavailable(result, grid);
          }
          _draftMessage = _blockedDraftRows.isNotEmpty
              ? 'All inputs are linked or in a group'
              : 'Could not read Main';
        }
      case 'rebase':
        final owner = request.owner;
        final names = [
          ModelNames.of(owner.model),
          if (owner.deskName.trim().isNotEmpty &&
              owner.deskName != ModelNames.of(owner.model))
            owner.deskName,
          owner.address,
        ];
        if (identical(request.draft, _document) &&
            _canRebase(owner, request.draft)) {
          _rebase = MixDraftRebase.read(
            result,
            request.draft!,
            _draftGrid!,
            names.join(' · '),
          );
        }
        if (_rebase == null) _draftMessage = 'Could not review mixer';
      case 'compare':
        final review = MixDraftReview.read(result, request.draft!);
        if (result['status'] == 'expired') {
          _draftBinding = null;
          _draftMessage = 'Review expired';
        } else if (review == null) {
          _cancelReturnedReview(request, result);
          _draftMessage = 'Comparison unavailable';
        } else {
          _comparison = review;
          _draftPermitUntil = request.started + review.validForMs;
          if (review.reviewId != null && !_draftScopeCurrent(review)) {
            _releaseDraftReview();
            _draftMessage = 'Inputs changed';
          } else if (review.reviewId == null &&
              review.rows.any(
                (r) => r.status == MixDraftDifferenceStatus.proposed,
              ) &&
              !review.rows.any(
                (r) =>
                    r.status == MixDraftDifferenceStatus.conflict ||
                    r.status == MixDraftDifferenceStatus.blocked,
              )) {
            _draftMessage = 'Check input paths';
          }
        }
      case 'apply':
        _releaseDraftReview(cancel: false);
        final outcome = MixDraftProgress.read(
          result,
          request.review!,
          request.selected,
        );
        _outcome = outcome;
        _draftMessage = switch (outcome.status) {
          MixDraftApplyStatus.unconfirmed => 'Check mixer',
          MixDraftApplyStatus.rejected => 'Changes blocked',
          MixDraftApplyStatus.expired => 'Review expired',
          _ => null,
        };
    }
    _showDraft();
  }

  @override
  void _pollMixDraft() {
    if (_draftDisposed) return;
    final now = _draftClock.elapsedMilliseconds;
    if (_lateDrafts.isNotEmpty) {
      _lateDrafts.removeWhere(
        (_, r) => now > r.until + 30000 || !_sameDraftHost(r.owner),
      );
    }
    final request = _draftCall;
    if (_gridBinding == null && request == null && _draftBinding == null) {
      return;
    }
    final owner = _draftOwner;
    if (_gridBinding != null && _gridBinding != owner ||
        _draftBinding != null && _draftBinding != owner ||
        request != null && request.owner != owner) {
      _interruptMixDraft();
      return;
    }
    if (request != null) {
      if (now >= request.until) {
        _failDraft(request);
      } else if (request.writing &&
          !request.stopped &&
          !_draftScopeCurrent(request.review!, applying: true)) {
        _stopDraftCall(request);
        _draftMessage = 'Stopping…';
        _showDraft();
      }
      return;
    }
    final review = _comparison;
    if (review?.reviewId != null && !_draftScopeCurrent(review!)) {
      final expired = now >= _draftPermitUntil;
      _releaseDraftReview();
      _draftMessage = expired ? 'Review expired' : 'Inputs changed';
      _showDraft();
    }
  }

  @override
  void _interruptMixDraft({bool dispose = false}) {
    if (_draftDisposed) return;
    _draftDisposed = dispose;
    final request = _draftCall;
    if (request != null) {
      if (request.writing) {
        _stopDraftCall(request);
        _outcome = MixDraftProgress.uncertain;
        _finishDraft(request);
      } else {
        _forgetRead(request);
      }
    }
    _releaseDraftReview(cancel: request?.writing != true);
    _gridBinding = null;
    _draftGrid = null;
    _blockedDraftRows = const [];
    _draftBinding = null;
    if (dispose) {
      _lateDrafts.clear();
      _draftView.dispose();
      return;
    }
    _draftMessage = request?.writing == true ? 'Check mixer' : null;
    _showDraft();
  }
}

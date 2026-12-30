part of 'app_store.dart';

abstract interface class _AppStoreFeedbackEqContract
    implements FeedbackEqStore {
  void _receiveFeedbackEq(Map<String, dynamic> frame);
  void _pollFeedbackEq(double now);
  void _interruptFeedbackEq();
  bool _feedbackCommandAllowed(Map command);
}

typedef _FeedbackOwner = ({
  String client,
  String writer,
  String driver,
  String key,
  int epoch,
  int session,
  int ch,
});

/// One receipt per engine client. Neither leaving EQ nor a disappearing
/// analyzer releases the receipt or changes any processor.
mixin _AppStoreFeedbackEq on _AppStoreContext {
  final _feedback = ValueNotifier<FeedbackEqView?>(null);
  _FeedbackOwner? _feedbackOwner;
  String? _feedbackToken, _observation;
  int _feedbackAccess = 0, _feedbackSequence = 0;
  double _reviewUntil = 0;
  bool _reviewOpen = false;
  bool _reviewDisposed = false;
  ({String id, String payload, double deadline})? _feedbackRequest;

  @override
  FeedbackEqStore get feedbackEq => this;
  @override
  ValueListenable<FeedbackEqView?> get feedbackReview => _feedback;

  void _disposeFeedbackEq() {
    _reviewDisposed = true;
    _feedbackRequest = null;
    _feedbackOwner = null;
    _feedbackToken = null;
    _feedback.dispose();
  }

  bool _sameWriter(_FeedbackOwner owner) =>
      owner.client == _clientId && owner.writer == engine.clientId;

  bool _feedbackAllowed(_FeedbackOwner owner, {int? band}) {
    if (!_sameWriter(owner) ||
        !engine.connected ||
        !engine.capsReady ||
        !engine.inputProcessorGuard ||
        owner.session != engine.session ||
        owner.driver != engine.driver ||
        owner.epoch != engine.syncEpoch ||
        !engine.strips.any((s) => s.key == owner.key && s.ch == owner.ch) ||
        !accessTargetAllowed(owner.key)) {
      return false;
    }
    final pair = engine.stereoPairs
        .where((p) => p.contains(owner.ch))
        .firstOrNull;
    final members = pair ?? [owner.ch];
    for (final ch in members) {
      final holder = engine.locks[ch];
      if ((holder != null && holder != engine.clientId) ||
          !_accessParamAllowed(ch, _eqLeaf(ch)) ||
          (band != null && !_accessParamAllowed(ch, 'eq${band}_gain')) ||
          _presetEditingBlocked(ch, _eqLeaf(ch))) {
        return false;
      }
    }
    return !_maps.pending.keys.any((key) {
      final item = ps.splitKey(key);
      return item != null &&
          members.contains(item.ch) &&
          (item.id == 'link' ||
              item.id.startsWith('eq') ||
              item.id.startsWith('hpf_'));
    });
  }

  bool _signalCurrent(_FeedbackOwner owner) {
    final live = audioSpectrum.value;
    return _reviewOpen &&
        stripKey == owner.key &&
        _channel == owner.ch &&
        _feedbackAccess == controlAccessEpoch &&
        live != null &&
        live.isFresh &&
        spectrumMatchesEq &&
        live.ch == owner.ch &&
        live.feedbackCandidateId == _observation &&
        _observation != null &&
        _nowMs() < _reviewUntil;
  }

  @override
  bool openFeedbackReview(AudioSpectrumFrame? frame) {
    if (_reviewOpen || _reviewDisposed) return false;
    final previous = _feedback.value;
    if (previous != null && previous.pending) {
      _reviewOpen = true;
      if (previous.busy == null && previous.phase != FeedbackEqPhase.lost) {
        feedbackAction(previous, FeedbackEqAction.status);
      }
      return true;
    }
    final bin = frame?.feedbackCandidateBin;
    final epoch = engine.syncEpoch;
    if (frame == null ||
        bin == null ||
        frame.feedbackCandidateId == null ||
        frame.ch != _channel ||
        !spectrumMatchesEq ||
        frame.epoch != audioSpectrum.value?.epoch ||
        frame.feedbackCandidateId != audioSpectrum.value?.feedbackCandidateId ||
        bin != audioSpectrum.value?.feedbackCandidateBin ||
        !frame.isFresh ||
        epoch == null ||
        engine.clientId.isEmpty ||
        _feedbackRequest != null) {
      return false;
    }
    _reviewOpen = true;
    _feedbackOwner = (
      client: _clientId,
      writer: engine.clientId,
      driver: engine.driver,
      epoch: epoch,
      session: engine.session,
      key: stripKey,
      ch: _channel,
    );
    _observation = frame.feedbackCandidateId;
    _feedbackToken = null;
    _feedbackAccess = controlAccessEpoch;
    _reviewUntil = _nowMs() + 15000;
    final view = FeedbackEqView(
      strip: captureNameTarget(_channel)?.label ?? stripKey,
      low: frame.bandEdgesHz[bin],
      high: frame.bandEdgesHz[bin + 1],
      phase: FeedbackEqPhase.reading,
    );
    _feedback.value = view;
    feedbackAction(view, FeedbackEqAction.preview);
    return true;
  }

  void _forgetFeedback() {
    _feedbackRequest = null;
    _feedbackOwner = null;
    _feedbackToken = null;
    _observation = null;
    _feedback.value = null;
  }

  @override
  void closeFeedbackReview() {
    if (_reviewDisposed) return;
    _reviewOpen = false;
    final view = _feedback.value;
    if (view == null || view.pending) return;
    if (view.phase == FeedbackEqPhase.preview && view.busy == null) {
      feedbackAction(view, FeedbackEqAction.cancel);
    }
    // A later preview replaces an unfinished read. A detached dialog can
    // never submit the result or consume a pending restore.
    _forgetFeedback();
  }

  bool _maySend(
    _FeedbackOwner owner,
    FeedbackEqView view,
    FeedbackEqAction action,
  ) {
    if (!_sameWriter(owner)) return false;
    if (action == FeedbackEqAction.status ||
        action == FeedbackEqAction.dismiss ||
        action == FeedbackEqAction.cancel) {
      return true;
    }
    if (!_reviewOpen ||
        _feedbackAccess != controlAccessEpoch ||
        !_feedbackAllowed(owner, band: view.cut?.band)) {
      return false;
    }
    return switch (action) {
      FeedbackEqAction.preview => _signalCurrent(owner),
      FeedbackEqAction.apply =>
        _signalCurrent(owner) &&
            view.cut != null &&
            supports('eq${view.cut!.band}_gain'),
      FeedbackEqAction.restore || FeedbackEqAction.keep => view.cut != null,
      _ => false,
    };
  }

  @override
  void feedbackAction(FeedbackEqView view, FeedbackEqAction action) {
    final owner = _feedbackOwner;
    if (owner == null ||
        !identical(view, _feedback.value) ||
        view.busy != null ||
        _feedbackRequest != null) {
      return;
    }
    final permitted = switch (action) {
      FeedbackEqAction.preview => view.phase == FeedbackEqPhase.reading,
      FeedbackEqAction.apply ||
      FeedbackEqAction.cancel => view.phase == FeedbackEqPhase.preview,
      FeedbackEqAction.status => view.pending,
      FeedbackEqAction.restore ||
      FeedbackEqAction.keep => view.phase == FeedbackEqPhase.applied,
      FeedbackEqAction.dismiss => const {
        FeedbackEqPhase.stale,
        FeedbackEqPhase.uncertain,
        FeedbackEqPhase.lost,
      }.contains(view.phase),
    };
    if (!permitted) return;
    if (view.phase == FeedbackEqPhase.lost &&
        action == FeedbackEqAction.dismiss) {
      _forgetFeedback();
      return;
    }
    if (!_maySend(owner, view, action)) {
      final detached =
          _clientId != owner.client ||
          (engine.clientId.isNotEmpty && engine.clientId != owner.writer);
      _feedback.value = view.update(
        !view.pending
            ? FeedbackEqPhase.refused
            : detached
            ? FeedbackEqPhase.lost
            : FeedbackEqPhase.verify,
        message: detached
            ? 'The connection ended. Check the mixer.'
            : 'Check the signal, access and connection.',
      );
      return;
    }
    final id =
        'feedback-${DateTime.now().microsecondsSinceEpoch}-${++_feedbackSequence}';
    final payload = jsonEncode({
      'cmd': 'feedback_eq',
      'request_id': id,
      'operation': action.name,
      'driver': owner.driver,
      'epoch': owner.epoch,
      if (action != FeedbackEqAction.status) ...{
        'key': owner.key,
        'token': action == FeedbackEqAction.preview
            ? _observation
            : _feedbackToken,
      },
    });
    _feedbackRequest = (id: id, payload: payload, deadline: _nowMs() + 10000);
    _feedback.value = view.update(view.phase, busy: action);
    unawaited(
      _command(owner.client, payload).catchError((Object _) {
        if (_feedbackRequest?.id == id) _interruptFeedbackEq();
      }),
    );
  }

  @override
  bool _feedbackCommandAllowed(Map command) {
    final view = _feedback.value;
    final owner = _feedbackOwner;
    return view != null &&
        owner != null &&
        view.busy != null &&
        _feedbackRequest?.payload == jsonEncode(command) &&
        _maySend(owner, view, view.busy!);
  }

  @override
  void _interruptFeedbackEq() {
    if (_reviewDisposed) return;
    final view = _feedback.value;
    if (view == null) return;
    _feedbackRequest = null;
    final pending = view.pending;
    _feedback.value = view.update(
      pending ? FeedbackEqPhase.verify : FeedbackEqPhase.refused,
      message: pending
          ? 'Check the EQ change on the mixer.'
          : 'Review expired.',
    );
  }

  @override
  void _pollFeedbackEq(double now) {
    final request = _feedbackRequest;
    final owner = _feedbackOwner;
    final view = _feedback.value;
    if (owner == null || view == null) return;
    if (request != null && request.deadline <= now ||
        view.phase == FeedbackEqPhase.preview &&
            view.busy == null &&
            !_signalCurrent(owner)) {
      _interruptFeedbackEq();
    }
  }

  FeedbackEqCut? _readFeedbackCut(Map data, FeedbackEqView view) {
    final band = data['band'], frequency = data['frequency_hz'];
    final before = data['before_db'], after = data['after_db'];
    final range = data['range_hz'];
    bool matches(Object? value, double hz) =>
        value is num && value.isFinite && (value - hz).abs() < hz * .000002;
    if (band is! int ||
        band < 1 ||
        range is! List ||
        range.length != 2 ||
        !matches(range.first, view.low) ||
        !matches(range.last, view.high) ||
        frequency is! num ||
        !frequency.isFinite ||
        frequency < range.first ||
        frequency >= range.last ||
        before is! num ||
        !before.isFinite ||
        after is! num ||
        !after.isFinite ||
        after >= before ||
        before - after > 1.00001) {
      return null;
    }
    return (
      band: band,
      frequency: frequency.toDouble(),
      before: before.toDouble(),
      after: after.toDouble(),
    );
  }

  @override
  void _receiveFeedbackEq(Map<String, dynamic> frame) {
    final owner = _feedbackOwner;
    final view = _feedback.value;
    final request = _feedbackRequest;
    if (owner == null ||
        request == null ||
        view == null ||
        frame['request_id'] != request.id ||
        frame['operation'] != view.busy?.name ||
        frame['driver'] != owner.driver ||
        frame['epoch'] != owner.epoch) {
      return;
    }
    _feedbackRequest = null;
    final result = frame['result'];
    if (result is! Map || !_sameWriter(owner)) {
      _interruptFeedbackEq();
      return;
    }
    final status = result['status'];
    final action = view.busy;
    if (status == 'rejected' || status == 'unsupported') {
      final message = result['message'];
      final read =
          action == FeedbackEqAction.preview ||
          action == FeedbackEqAction.apply;
      _feedback.value = view.update(
        read ? FeedbackEqPhase.refused : FeedbackEqPhase.verify,
        message: message is String && message.isNotEmpty
            ? plainMessage(message)
            : 'The EQ cut is not possible now.',
      );
      return;
    }
    if (action == FeedbackEqAction.restore &&
            status == 'restored' &&
            result['key'] == owner.key &&
            result['gain_db'] == view.cut?.before ||
        action == FeedbackEqAction.keep && status == 'kept' ||
        action == FeedbackEqAction.dismiss && status == 'dismissed' ||
        action == FeedbackEqAction.cancel && status == 'cancelled') {
      _forgetFeedback();
      return;
    }
    if (action == FeedbackEqAction.status &&
        const {'idle', 'expired', 'preview'}.contains(status)) {
      // The original command may have finished while its reply was lost.
      // Never call an absent receipt a successful restore.
      _feedback.value = view.update(
        FeedbackEqPhase.lost,
        message: 'There was no answer about that change. Check the mixer.',
      );
      return;
    }
    final cut = _readFeedbackCut(result, view);
    final token = result['token'];
    if (cut == null ||
        result['key'] != owner.key ||
        result['driver'] != owner.driver ||
        result['epoch'] != owner.epoch ||
        token is! String ||
        token.length != 24 ||
        (view.cut != null && view.cut != cut) ||
        (action != FeedbackEqAction.status && token == _feedbackToken)) {
      _interruptFeedbackEq();
      return;
    }
    if (action == FeedbackEqAction.preview && status == 'preview') {
      final leaf = 'eq${cut.band}_gain';
      final metadata = paramMetadata(leaf);
      final grid = ParameterGrid.fromMetadata(metadata);
      if (!_signalCurrent(owner) ||
          !_feedbackAllowed(owner, band: cut.band) ||
          !supports(leaf) ||
          grid == null ||
          !grid.includes(cut.before) ||
          !grid.includes(cut.after)) {
        _interruptFeedbackEq();
        return;
      }
      _feedbackToken = token;
      _feedback.value = view.update(FeedbackEqPhase.preview, cut: cut);
      return;
    }
    if (!view.pending || view.cut == null) {
      _interruptFeedbackEq();
      return;
    }
    if (status == 'applied' &&
        (action == FeedbackEqAction.apply ||
            action == FeedbackEqAction.status)) {
      _feedbackToken = token;
      if (!_feedbackAllowed(owner, band: cut.band)) {
        _feedback.value = view.update(
          FeedbackEqPhase.verify,
          message: 'Check access and the original connection.',
        );
        return;
      }
      _feedbackAccess = controlAccessEpoch;
      _feedback.value = view.update(FeedbackEqPhase.applied);
      return;
    }
    if (status == 'stale' || status == 'uncertain') {
      _feedbackToken = token;
      final stale = status == 'stale';
      _feedback.value = view.update(
        stale ? FeedbackEqPhase.stale : FeedbackEqPhase.uncertain,
        message: stale
            ? 'The EQ or connection changed. Restore stopped.'
            : 'Change unconfirmed. Check the original mixer.',
      );
      return;
    }
    _interruptFeedbackEq();
  }
}

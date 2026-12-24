part of 'app_store.dart';

abstract interface class _AppStoreInputLinkContract {
  bool _ownsInputLink(Map command);
  void _pollInputLink(double now);
  void _receiveInputLink(Map<String, dynamic> frame);
  void _interruptInputLink();
}

class _PairIntent {
  final ChannelNameTarget target;
  final List<ChannelNameTarget> pair;
  final Object scope;
  final bool linked;
  final double expires;
  _PairIntent(this.target, this.pair, this.scope, this.linked, this.expires);

  String? token;
  ChannelLinkReview? review;
  final values = <int, Map<String, Object>>{};
}

class _PairRequest {
  final _PairIntent intent;
  final String id, payload;
  final double deadline;
  final done = Completer<String?>();
  bool confirmed = false;
  _PairRequest(this.intent, this.id, this.payload, this.deadline);
  bool get applying => intent.token != null;
}

mixin _AppStoreInputLink on _AppStoreContext {
  _PairIntent? _reviewedPair;
  _PairRequest? _pairRequest;
  int _pairSequence = 0;

  @override
  bool get reviewsInputLinks => engine.inputLinkPreview;

  Object? get _pairScope =>
      reviewsInputLinks &&
          engine.capsReady &&
          engine.connected &&
          engine.syncEpoch != null &&
          engine.clientId.isNotEmpty
      ? (
          _clientId,
          engine.clientId,
          engine.driver,
          engine.session,
          engine.syncEpoch,
          controlAccessEpoch,
        )
      : null;

  bool _currentPair(_PairIntent intent) {
    if (intent.scope != _pairScope) return false;
    final pair = engine.stereoPairs
        .where((p) => p.contains(intent.target.channel))
        .singleOrNull;
    if (pair == null || pair.length != intent.pair.length) return false;
    for (final (i, member) in intent.pair.indexed) {
      final ch = member.channel;
      if (pair[i] != ch ||
          !engine.strips.any((s) => s.ch == ch && s.key == member.key) ||
          !engine.valueCurrent(ch, 'link') ||
          ps.isPending(_maps, ch, 'link') ||
          !accessTargetAllowed(member.key) ||
          linkEditError(member) != null) {
        return false;
      }
    }
    return true;
  }

  bool _canReviewPair(_PairIntent intent) {
    if (_nowMs() >= intent.expires || !_currentPair(intent)) return false;
    for (final member in intent.pair) {
      final ch = member.channel;
      final current = captureNameTarget(ch);
      if (linkedForChannel(member) != !intent.linked ||
          current?.name != member.name ||
          current?.label != member.label ||
          current?.compactLabel != member.compactLabel ||
          ps.isPending(_maps, ch, 'name')) {
        return false;
      }
      final values = intent.values[ch];
      if (values != null &&
          values.entries.any(
            (e) =>
                engine.params[ch]?[e.key] != e.value ||
                ps.isPending(_maps, ch, e.key),
          )) {
        return false;
      }
    }
    return true;
  }

  @override
  bool _ownsInputLink(Map command) {
    final request = _pairRequest;
    return request != null &&
        !request.confirmed &&
        jsonEncode(command) == request.payload &&
        _canReviewPair(request.intent);
  }

  @override
  Future<ChannelLinkReview> previewLink(
    ChannelNameTarget target,
    bool linked,
  ) async {
    final scope = _pairScope;
    final pair = engine.stereoPairs
        .where((p) => p.contains(target.channel))
        .singleOrNull;
    if (scope == null ||
        pair == null ||
        _pairRequest != null ||
        linkEditError(target) != null) {
      throw StateError('Pair unavailable.');
    }
    final members = <ChannelNameTarget>[
      for (final ch in pair) ?captureNameTarget(ch),
    ];
    if (members.length != pair.length ||
        members.map((m) => m.key).toSet().length != pair.length) {
      throw StateError('Check both inputs.');
    }
    _reviewedPair = null;
    // Start the clock before the round trip. Only the engine owns the token.
    final intent = _PairIntent(
      target,
      members,
      scope,
      linked,
      _nowMs() + 60000,
    );
    if (!_canReviewPair(intent)) {
      throw StateError('Pair changed. Review again.');
    }
    final error = await _sendPair(intent);
    if (error != null) throw StateError(error);
    if (intent != _reviewedPair || intent.review == null) {
      throw StateError('Pair changed. Review again.');
    }
    return intent.review!;
  }

  @override
  bool linkReviewCurrent(ChannelLinkReview review) {
    final intent = _reviewedPair;
    return intent != null &&
        identical(intent.review, review) &&
        _canReviewPair(intent);
  }

  @override
  void discardLinkReview(ChannelLinkReview review) {
    if (identical(_reviewedPair?.review, review)) _reviewedPair = null;
  }

  @override
  Future<String?> applyLink(ChannelLinkReview review) async {
    if (_pairRequest != null || !linkReviewCurrent(review)) {
      return 'Pair changed. Review again.';
    }
    final intent = _reviewedPair!;
    _reviewedPair = null;
    return _sendPair(intent);
  }

  Future<String?> _sendPair(_PairIntent intent) {
    final id =
        'pair-${DateTime.now().microsecondsSinceEpoch}-${++_pairSequence}';
    final payload = jsonEncode({
      'cmd': 'input_link',
      'request_id': id,
      'driver': engine.driver,
      'epoch': engine.syncEpoch,
      'key': intent.target.key,
      'linked': intent.linked,
      'operation': intent.token == null ? 'preview' : 'apply',
      if (intent.token != null) 'preview_id': intent.token,
    });
    final request = _pairRequest = _PairRequest(
      intent,
      id,
      payload,
      _nowMs() + 15000,
    );
    unawaited(
      _command(_clientId, payload).catchError((Object _) {
        if (identical(_pairRequest, request)) _interruptInputLink();
      }),
    );
    return request.done.future;
  }

  void _finishPair(String? error) {
    final request = _pairRequest;
    _pairRequest = null;
    request?.done.complete(error);
  }

  @override
  void _interruptInputLink() {
    _reviewedPair = null;
    _finishPair(
      _pairRequest?.applying == true
          ? 'Link not confirmed. Check both inputs.'
          : 'That did not work. Try again.',
    );
  }

  @override
  void _receiveInputLink(Map<String, dynamic> frame) {
    final request = _pairRequest;
    if (request == null ||
        frame['request_id'] != request.id ||
        request.confirmed) {
      return;
    }
    final intent = request.intent;
    if (intent.scope != _pairScope ||
        frame['epoch'] != engine.syncEpoch ||
        frame['driver'] != engine.driver ||
        frame['key'] != intent.target.key ||
        frame['linked'] != intent.linked ||
        frame['operation'] != (request.applying ? 'apply' : 'preview') ||
        _nowMs() >= request.deadline) {
      _interruptInputLink();
      return;
    }
    if (frame['status'] == 'refused') {
      final message = frame['message'];
      _finishPair(
        message is String && message.isNotEmpty
            ? plainMessage(message)
            : 'Pair refused.',
      );
      return;
    }
    final keys = intent.pair.map((m) => m.key).toList();
    final rows = frame['changes'];
    if (frame['members'] is! List ||
        !listEquals<Object?>(frame['members'], keys) ||
        rows is! List) {
      _interruptInputLink();
      return;
    }
    final changes = <ChannelLinkChange>[];
    for (final row in rows) {
      if (row
          case {
            'key': final String key,
            'field': final String field,
            'label': final String label,
            'before': final String before,
            'after': final String after,
          }
          when keys.contains(key) &&
              field.isNotEmpty &&
              label.isNotEmpty &&
              before != after) {
        changes.add((
          key: key,
          field: field,
          label: label,
          before: before,
          after: after,
        ));
      } else {
        _interruptInputLink();
        return;
      }
    }
    if (request.applying) {
      if (frame['status'] == 'confirmed' &&
          listEquals(intent.review!.changes, changes)) {
        // The two link broadcasts can arrive in a later poll.
        request.confirmed = true;
      } else {
        _interruptInputLink();
      }
      return;
    }
    final token = frame['preview_id'];
    if (frame['status'] != 'preview' ||
        token is! String ||
        token.isEmpty ||
        token.length > 128 ||
        !_canReviewPair(intent)) {
      _interruptInputLink();
      return;
    }
    // Invalidate visible differences promptly. The driver checks the full
    // native capture again, including changes absent from the local cache.
    for (final member in intent.pair) {
      final values = engine.params[member.channel];
      intent.values[member.channel] = {
        for (final change in changes)
          if (values?[change.field] case final Object v) change.field: v,
      };
    }
    intent.token = token;
    intent.review = ChannelLinkReview(intent.linked, intent.pair, changes);
    _reviewedPair = intent;
    _finishPair(null);
  }

  @override
  void _pollInputLink(double now) {
    final intent = _reviewedPair;
    if (intent != null && !_canReviewPair(intent)) {
      _reviewedPair = null;
      notifyListeners();
    }
    final request = _pairRequest;
    if (request == null) return;
    if (now >= request.deadline || !_currentPair(request.intent)) {
      _interruptInputLink();
    } else if (request.confirmed &&
        request.intent.pair.every(
          (member) =>
              _maps.confirmed[member.channel]?['link'] == request.intent.linked,
        )) {
      _finishPair(null);
    }
  }
}

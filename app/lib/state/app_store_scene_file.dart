part of 'app_store.dart';

abstract interface class _AppStoreSceneFileContract implements SceneFileStore {
  void _pollSceneFiles(double now);
  void _receiveSceneFile(Map<String, dynamic> frame);
  bool _refuseSceneFile(String id, String message);
}

class _SceneFileRequest {
  final String client;
  final double deadline;
  final SceneFileCapture? capture;
  final done = Completer<Map<String, dynamic>>();
  _SceneFileRequest(this.client, this.deadline, this.capture);
}

// Only a current-mix capture depends on the active desk. Editing a received
// document remains offline even after the desk disconnects.
mixin _AppStoreSceneFiles on _AppStoreContext {
  final _pendingSceneFiles = <String, _SceneFileRequest>{};
  int _sceneFileSequence = 0;
  bool _sceneFilesClosed = false;

  SceneFileCapture? get _sceneSource {
    final epoch = engine.syncEpoch;
    if (!engine.connected ||
        !engine.capsReady ||
        epoch == null ||
        engine.clientId.isEmpty ||
        engine.model.isEmpty ||
        engine.linkIp.isEmpty) {
      return null;
    }
    return (
      provider: engine.driver,
      label: engine.shownModel,
      epoch: epoch,
      owner: (_clientId, engine.clientId, engine.session, engine.linkIp),
    );
  }

  @override
  String? get currentSceneMixer => _sceneSource?.label;

  @override
  SceneFileSession get sceneFileSession => (
    owner: (
      _clientId,
      engine.clientId,
      engine.session,
      engine.driver,
      engine.linkIp,
      _sceneFilesClosed,
    ),
    epoch: engine.syncEpoch,
  );

  @override
  Future<Map<(String, String), Object>> previewSceneTransfer(
    SceneFileTransfer transfer,
  ) async {
    final session = sceneFileSession;
    final result = await _sceneFileRequest(transfer.action());
    if (session != sceneFileSession) {
      throw const SceneFileException(
        'The connection changed. Choose the file again.',
      );
    }
    return transfer.verify(result['report']);
  }

  @override
  Future<List<SceneFileFormat>> sceneFileFormats() async {
    final source = _sceneSource;
    final result = await _sceneFileRequest({'op': 'formats'});
    final formats = result['formats'];
    if (formats is! List) {
      throw const SceneFileException('The file formats could not be read.');
    }
    final current = source == _sceneSource ? source : null;
    return List.unmodifiable(
      formats.map((item) => SceneFileFormat.parse(item, source: current)),
    );
  }

  @override
  Future<SceneFileReport> captureSceneFile(SceneFileFormat format) async {
    final result = await _readCurrentScene(format);
    final report = SceneFileReport.parse(format, result['report']);
    if (report.changes.isNotEmpty) {
      throw const SceneFileException('The current mix could not be read.');
    }
    return report;
  }

  @override
  Future<SceneFileComparison> compareSceneFile(
    SceneFileFormat format,
    SceneFileReport document,
  ) async {
    if (!format.canCompare) {
      throw const SceneFileException('The scene cannot be compared with the mixer now.');
    }
    final result = await _readCurrentScene(format, text: document.text);
    return SceneFileComparison.parse(format, document, result['comparison']);
  }

  Future<Map<String, dynamic>> _readCurrentScene(
    SceneFileFormat format, {
    String? text,
  }) async {
    final source = format.capture;
    if (source == null || source != _sceneSource) {
      throw const SceneFileException('Mixer changed. Reopen the scene picker.');
    }
    final result = await _sceneFileRequest({
      'op': text == null ? 'capture' : 'compare',
      'text': ?text,
      'provider': format.provider,
      'format': format.format,
      'epoch': source.epoch,
    }, capture: source);
    if (source != _sceneSource ||
        result['source'] != 'current_mix' ||
        result['epoch'] != source.epoch) {
      throw const SceneFileException('The mixer was not read completely. Try again.');
    }
    return result;
  }

  @override
  Future<SceneFileReport> previewSceneFile(
    SceneFileFormat format,
    String text, {
    List<Map<String, dynamic>> edits = const [],
  }) async {
    if (text.isEmpty ||
        text.length > format.maxBytes ||
        utf8.encode(text).length > format.maxBytes) {
      throw const SceneFileException('The scene file is empty or too large.');
    }
    final result = await _sceneFileRequest({
      'op': edits.isEmpty ? 'inspect' : 'preview',
      'provider': format.provider,
      'format': format.format,
      'text': text,
      if (edits.isNotEmpty) 'edits': edits,
    });
    return SceneFileReport.parse(format, result['report']);
  }

  Future<Map<String, dynamic>> _sceneFileRequest(
    Map<String, dynamic> action, {
    SceneFileCapture? capture,
  }) async {
    if (_api is! LocalSceneFileEngine || _sceneFilesClosed) {
      throw const SceneFileException(
        'Scene files are not available here.',
      );
    }
    if (_pendingSceneFiles.length >= 4) {
      throw const SceneFileException(
        'Wait for the current file previews to finish.',
      );
    }
    final id =
        'scene-file-${DateTime.now().microsecondsSinceEpoch}-${++_sceneFileSequence}';
    final command = jsonEncode({
      'cmd': 'scene_file',
      'request_id': id,
      'action': action,
    });
    if (utf8.encode(command).length > 3 << 20) {
      throw const SceneFileException('The scene file is too large.');
    }
    final pending = _SceneFileRequest(
      _clientId,
      _nowMs() + (capture == null ? 15000 : 30000),
      capture,
    );
    _pendingSceneFiles[id] = pending;
    unawaited(
      _command(_clientId, command).catchError((Object error) {
        _failSceneFile(id, 'Could not open the scene file. Try again.');
      }),
    );
    return pending.done.future;
  }

  void _failSceneFile(String id, String message) {
    _pendingSceneFiles
        .remove(id)
        ?.done
        .completeError(SceneFileException(message));
  }

  @override
  void _receiveSceneFile(Map<String, dynamic> frame) {
    final pending = _pendingSceneFiles.remove(frame['request_id']);
    if (pending == null) return;
    final result = frame['result'];
    if (_clientId != pending.client) {
      pending.done.completeError(
        const SceneFileException('The connection changed. Try again.'),
      );
    } else if (result is! Map<String, dynamic> || result['ok'] != true) {
      final reason = result is Map ? result['message'] : null;
      pending.done.completeError(
        SceneFileException(
          reason is String ? plainMessage(reason) : 'Could not process the scene file.',
        ),
      );
    } else {
      pending.done.complete(result);
    }
  }

  @override
  bool _refuseSceneFile(String id, String message) {
    if (!_pendingSceneFiles.containsKey(id)) return false;
    _failSceneFile(id, message);
    return true;
  }

  @override
  void _pollSceneFiles(double now) {
    if (_pendingSceneFiles.isEmpty) return;
    for (final entry in _pendingSceneFiles.entries.toList()) {
      if (entry.value.capture != null && entry.value.capture != _sceneSource) {
        _failSceneFile(entry.key, 'The mixer changed meanwhile. Try again.');
      } else if (entry.value.client != _clientId ||
          now >= entry.value.deadline) {
        _failSceneFile(
          entry.key,
          'There was no answer in time. Try again.',
        );
      }
    }
  }

  void _closeSceneFiles() {
    _sceneFilesClosed = true;
    for (final id in _pendingSceneFiles.keys.toList()) {
      _failSceneFile(id, 'The connection was closed.');
    }
  }
}

import 'dart:io' show Platform;
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart' show kIsWeb;

import '../core/file_dialog.dart';
import '../core/layout_file_store.dart';
import '../mixer/controller.dart';
import '../mixer/layout_file.dart';
import '../mixer/layout_match.dart';
import '../mixer/layout_setups.dart';
import '../mixer/start_layout.dart';
import '../settings/prefs.dart';

/// Layout files over the system's own file and share dialogs.
class ShellLayoutFileStore implements LayoutFileStore {
  final MixerController _mixer;
  ShellLayoutFileStore(this._mixer);

  static const _fileName = 'OpenFader layout.json';
  PrefsService get _prefs => PrefsService.instance;

  @override
  String? get unavailable => !_mixer.connected
      ? 'Open a mixer first'
      : _mixer.edit.active
      ? 'Finish editing the layout first'
      // Only its channels tell which strips of a layout it has.
      : !_mixer.store.engine.capsReady || _mixer.store.engine.strips.isEmpty
      ? 'Wait until the mixer is read'
      : null;

  @override
  bool get hasPrevious => _prefs.hasPreviousLayout(_mixer.mixerScope);

  @override
  bool get canShare =>
      !kIsWeb && (Platform.isAndroid || Platform.isIOS || Platform.isMacOS);

  void _check() {
    if (unavailable case final reason?) throw StateError('$reason.');
  }

  /// With the names of the channels, to find them on another mixer.
  LayoutFile _named(LayoutFile file) => switch (_mixer.layoutPlace) {
    final here? when file.from == null => file.madeOn(here),
    _ => file,
  };

  LayoutFit _fit(LayoutFile file) {
    _check();
    return _mixer.layoutFit(file) ??
        (throw StateError('Wait until the mixer is read.'));
  }

  @override
  String? fitOf(LayoutFile file) => _fit(file).note;

  Uint8List _bytes() {
    _check();
    return _named(_prefs.layoutFile(_mixer.mixerScope)).encode();
  }

  @override
  Future<bool> save() async => saveFileAs(
    title: 'Save layout',
    name: _fileName,
    mimeType: 'application/json',
    bytes: _bytes(),
  );

  @override
  Future<bool> share() async =>
      shareBytes(_bytes(), name: _fileName, mimeType: 'application/json');

  @override
  Future<PickedLayout?> pick() async {
    _check();
    // Some phones do not know the type of the file, so any file can be
    // chosen and is checked here.
    final file = await openDialog(
      () => FilePicker.pickFile(dialogTitle: 'Open layout'),
    );
    if (file == null) return null;
    final buffer = BytesBuilder();
    await for (final chunk in file.readAsByteStream()) {
      if (buffer.length + chunk.length > LayoutFile.maxBytes) {
        throw StateError('Choose an OpenFader layout file.');
      }
      buffer.add(chunk);
    }
    return (name: file.name, file: LayoutFile.parse(buffer.takeBytes()));
  }

  @override
  String get mixer => _mixer.mixerScope;

  void _sameMixer(String on) {
    if (on != mixer) {
      throw StateError('This is another mixer now. Nothing was changed.');
    }
  }

  @override
  Future<String> open(LayoutFile file, {required String on}) async {
    _sameMixer(on);
    final fit = _fit(file);
    await _prefs.openLayout(
      LayoutFile(fit.setup, appearance: file.appearance, accent: file.accent),
      _mixer.mixerScope,
    );
    return switch (fit.left) {
      final left? => 'Layout opened. $left',
      null => 'Layout opened',
    };
  }

  @override
  Future<void> startFrom(StartLayout start, {required String on}) async {
    _check();
    _sameMixer(on);
    await _prefs.openLayout(start.file, _mixer.mixerScope);
  }

  @override
  Future<void> goBack() {
    if (_mixer.edit.active) {
      throw StateError('Finish editing the layout first.');
    }
    return _prefs.restorePreviousLayout(_mixer.mixerScope);
  }

  @override
  List<LayoutSetup> get setups => _prefs.layoutSetups(_mixer.mixerScope);

  @override
  String get setup => _prefs.layoutSetup(_mixer.mixerScope);

  @override
  Future<void> useSetup(LayoutSetup setup) async {
    _check();
    await _prefs.useLayoutSetup(
      _mixer.mixerScope,
      setup.id,
      fit: _mixer.setupFit(setup),
    );
  }

  @override
  Future<void> addSetup(String name) async {
    _check();
    await _prefs.addLayoutSetup(_mixer.mixerScope, name);
  }

  @override
  Future<void> renameSetup(LayoutSetup setup, String name) async {
    _check();
    await _prefs.renameLayoutSetup(_mixer.mixerScope, setup.id, name);
  }

  @override
  Future<void> deleteSetup(LayoutSetup setup) async {
    _check();
    await _prefs.deleteLayoutSetup(_mixer.mixerScope, setup.id);
  }

  @override
  List<LayoutSetup> get backupSetups => [
    for (final setup in _prefs.fullLayoutSetups(_mixer.mixerScope))
      LayoutSetup(setup.id, setup.name, _named(setup.file!)),
  ];

  @override
  Future<void> addSetups(List<LayoutSetup> setups) async {
    _check();
    // They can be for a mixer that is not open now, so nothing is taken out.
    // One of another mixer is made to fit when it is used.
    await _prefs.addLayouts(_mixer.mixerScope, [
      for (final setup in setups)
        LayoutSetup(
          setup.id,
          setup.name,
          LayoutFile(setup.file!.setup, from: setup.file!.from),
        ),
    ]);
  }

  @override
  List<LayoutBackup> get backups => _prefs.layoutBackups(_mixer.mixerScope);
}

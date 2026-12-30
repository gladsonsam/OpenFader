import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart' show sha256;
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;
import 'package:path/path.dart' as p;
import 'package:url_launcher/url_launcher.dart';

import '../core/app_updates.dart';
import '../core/app_version.dart';
import '../core/support_folder.dart';
import 'desktop_integration.dart';

/// Null where no release has a file for this device. [busy] tells why nothing
/// can be downloaded or installed now.
AppUpdates? createAppUpdates({
  required DesktopIntegration? desktop,
  required bool Function() automatic,
  required String? Function() busy,
}) => Platform.isWindows || Platform.isLinux || Platform.isAndroid
    ? _Updates(desktop, automatic, busy)
    : null;

class _Updates extends AppUpdates {
  _Updates(this._desktop, this._automatic, this._busy) {
    _later(const Duration(seconds: 30));
  }

  static final _latest = Uri.parse(
    'https://api.github.com/repos/gladsonsam/OpenFader/releases/latest',
  );
  static const _app = MethodChannel('openfader/app');
  static const _answer = Duration(seconds: 15);

  final DesktopIntegration? _desktop;
  final bool Function() _automatic;
  final String? Function() _busy;
  Timer? _timer;
  ReleaseFile? _found;
  File? _file;
  bool _disposed = false;

  @override
  String status = '';
  @override
  bool working = false;
  @override
  bool get ready => _file != null;
  @override
  String get action => ready
      ? Platform.isAndroid
            ? 'Install update'
            : 'Restart to update'
      : _found != null
      ? 'Get update'
      : 'Check now';

  /// Only a copy that was installed by the setup, or an AppImage that this
  /// person may change, can be replaced. For others the download page opens.
  late final bool _replaceable =
      Platform.isAndroid ||
      (Platform.isWindows
          ? File(_beside('unins000.exe')).existsSync()
          : _appImage != null);

  static String _beside(String name) =>
      p.join(p.dirname(Platform.resolvedExecutable), name);

  static final String? _appImage = switch (Platform.environment['APPIMAGE']) {
    final String path when File(path).existsSync() => path,
    _ => null,
  };

  static String _fileName(String version) {
    final kind = Platform.isWindows
        ? 'windows-x64-setup.exe'
        : Platform.isLinux
        ? 'linux-x64.AppImage'
        : 'android.apk';
    return 'OpenFader-$version-$kind';
  }

  void _later(Duration wait) {
    _timer?.cancel();
    _timer = Timer(wait, () async {
      if (_automatic() && !ready) {
        if (_busy() != null) return _later(const Duration(minutes: 10));
        await _work(download: _fetches);
      }
      if (_disposed) return;
      _later(
        _busy() == null ? const Duration(days: 1) : const Duration(minutes: 10),
      );
    });
  }

  /// A telephone may pay for what it downloads, so there it is asked for.
  bool get _fetches => _automatic() && !Platform.isAndroid;

  @override
  Future<void> act() async {
    if (_file case final file?) return _install(file);
    if (_found != null && !_replaceable) return _openPage();
    if (_busy() case final reason?) throw StateError(reason);
    await _work(download: _found != null || _fetches);
  }

  Future<void> _openPage() =>
      launchUrl(Uri.parse(releasesPage), mode: LaunchMode.externalApplication);

  void _say(String text) {
    if (_disposed || status == text) return;
    status = text;
    notifyListeners();
  }

  Future<void> _work({required bool download}) async {
    if (working) return;
    working = true;
    _say('Checking');
    String result;
    try {
      final reply = await http
          .get(
            _latest,
            headers: const {
              'Accept': 'application/vnd.github+json',
              'User-Agent': 'OpenFader',
            },
          )
          .timeout(_answer);
      if (reply.statusCode != 200) throw HttpException('${reply.statusCode}');
      final found = _found = ReleaseFile.newer(
        jsonDecode(reply.body),
        appVersion,
        _fileName,
      );
      if (found == null) {
        await _clear();
        result = 'Up to date';
      } else {
        if (download && _replaceable) _file = await _download(found);
        result = 'Version ${found.version}${ready ? ' is ready' : ''}';
      }
    } on StateError catch (error) {
      result = error.message;
    } on FormatException {
      result = 'The update cannot be used';
    } on FileSystemException {
      result = 'The update could not be saved';
    } catch (_) {
      // A network of mixers often leads nowhere else.
      result = 'No internet';
    }
    working = false;
    _say(result);
  }

  static Future<String> get _folder async =>
      p.join(await supportFolder(), 'updates');

  static Future<void> _clear() async {
    final old = Directory(await _folder);
    if (await old.exists()) await old.delete(recursive: true);
  }

  Future<File> _download(ReleaseFile found) async {
    final file = File(p.join(await _folder, found.name));
    if (await _isRight(file, found)) return file;
    await _clear();
    await file.parent.create(recursive: true);
    final part = File('${file.path}.part');
    final client = http.Client();
    final sink = part.openWrite();
    try {
      final reply = await client
          .send(http.Request('GET', found.url))
          .timeout(_answer);
      if (reply.statusCode != 200) throw HttpException('${reply.statusCode}');
      var got = 0;
      await sink.addStream(
        reply.stream.timeout(_answer).map((bytes) {
          if (_busy() case final reason?) throw StateError(reason);
          got += bytes.length;
          if (got > found.size) throw const FormatException('Too long.');
          _say('Downloading ${got * 100 ~/ found.size}%');
          return bytes;
        }),
      );
    } finally {
      await sink.close();
      client.close();
    }
    if (!await _isRight(part, found)) throw const FormatException('Damaged.');
    return part.rename(file.path);
  }

  static Future<bool> _isRight(File file, ReleaseFile found) async =>
      await file.exists() &&
      await file.length() == found.size &&
      '${await sha256.bind(file.openRead()).first}' == found.sha256;

  Future<void> _install(File file) async {
    if (_busy() case final reason?) throw StateError(reason);
    if (!await _isRight(file, _found!)) {
      _file = null;
      _say('Download it again');
      return;
    }
    if (Platform.isAndroid) {
      await _app.invokeMethod<void>('install', file.path);
    } else if (Platform.isWindows) {
      // The setup asks this app to quit and opens it again.
      await Process.start(file.path, const [
        '/SILENT',
        '/NORESTART',
      ], mode: ProcessStartMode.detached);
    } else {
      final appImage = _appImage!;
      try {
        final fresh = await file.copy('$appImage.new');
        await Process.run('chmod', ['755', fresh.path]);
        await fresh.rename(appImage);
      } on FileSystemException {
        // It is where this person may not write.
        return _openPage();
      }
      await _desktop?.requestQuit(reopen: appImage);
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _timer?.cancel();
    super.dispose();
  }
}

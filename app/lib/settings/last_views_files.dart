import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:path_provider/path_provider.dart';

abstract final class LastViews {
  /// Older mixers make room for new ones.
  static const _kept = 4;
  static const _maxBytes = 4 << 20;

  /// Writes follow each other, so an older view never replaces a newer one.
  static Future<void> _turn = Future.value();

  static Future<Directory> _folder() async => Directory(
    '${(await getApplicationSupportDirectory()).path}/last-views',
  );

  static String _name(String addr) =>
      '${base64Url.encode(utf8.encode(addr.trim().toLowerCase()))}.jsonl';

  static Future<File> _file(String addr) async =>
      File('${(await _folder()).path}/${_name(addr)}');

  static Future<String?> read(String addr) async {
    try {
      final file = await _file(addr);
      if (!await file.exists() || await file.length() > _maxBytes) return null;
      return await file.readAsString();
    } catch (error) {
      debugPrint('The last view could not be read: $error');
      return null;
    }
  }

  static Future<void> save(String addr, String view) => _next(() async {
    if (view.length > _maxBytes) return;
    final file = await _file(addr);
    await file.parent.create(recursive: true);
    // A half written view must never replace a whole one.
    final part = File('${file.path}.part');
    await part.writeAsString(view, flush: true);
    await part.rename(file.path);
    final all = [
      await for (final entry in file.parent.list())
        if (entry is File && entry.path.endsWith('.jsonl'))
          (entry, (await entry.stat()).modified),
    ]..sort((a, b) => b.$2.compareTo(a.$2));
    for (final (old, _) in all.skip(_kept)) {
      await old.delete();
    }
  });

  static Future<void> forget(String addr) => _next(() async {
    final file = await _file(addr);
    if (await file.exists()) await file.delete();
  });

  static Future<void> forgetAll() => _next(() async {
    final folder = await _folder();
    if (await folder.exists()) await folder.delete(recursive: true);
  });

  static Future<void> _next(Future<void> Function() work) =>
      _turn = _turn.then((_) => work()).catchError((Object error) {
        debugPrint('The last view could not be changed: $error');
      });
}

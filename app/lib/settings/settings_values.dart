import 'package:shared_preferences_platform_interface/shared_preferences_async_platform_interface.dart';
import 'package:shared_preferences_platform_interface/shared_preferences_platform_interface.dart';
import 'package:shared_preferences_platform_interface/types.dart';

/// All that the app keeps, by its key.
///
/// The settings package has two interfaces, and most keys of the older one
/// begin with [prefix]. Both have to use the same values: with a copy each,
/// one would write its old copy over what the other has just saved.
abstract class SettingsValues {
  static const prefix = 'flutter.';

  Future<Map<String, Object>> read();

  /// Null removes a value. False when it could not be saved, and then the
  /// values are what they were.
  Future<bool> change(Map<String, Object?> changes);

  void useForAll() {
    SharedPreferencesStorePlatform.instance = _Store(this);
    SharedPreferencesAsyncPlatform.instance = _AsyncStore(this);
  }
}

class _Store extends SharedPreferencesStorePlatform {
  final SettingsValues _values;
  _Store(this._values);

  Future<Map<String, Object>> _matching(PreferencesFilter filter) async => {
    for (final MapEntry(:key, :value) in (await _values.read()).entries)
      if (key.startsWith(filter.prefix) &&
          (filter.allowList?.contains(key) ?? true))
        key: value,
  };

  static PreferencesFilter get _own =>
      PreferencesFilter(prefix: SettingsValues.prefix);

  @override
  Future<bool> setValue(String valueType, String key, Object value) =>
      _values.change({key: value});

  @override
  Future<bool> remove(String key) => _values.change({key: null});

  @override
  Future<bool> clear() => clearWithParameters(ClearParameters(filter: _own));

  @override
  Future<bool> clearWithParameters(ClearParameters parameters) async =>
      _values.change({
        for (final key in (await _matching(parameters.filter)).keys) key: null,
      });

  @override
  Future<Map<String, Object>> getAll() => _matching(_own);

  @override
  Future<Map<String, Object>> getAllWithParameters(
    GetAllParameters parameters,
  ) => _matching(parameters.filter);
}

final class _AsyncStore extends SharedPreferencesAsyncPlatform {
  final SettingsValues _values;
  _AsyncStore(this._values);

  Future<void> _change(Map<String, Object?> changes) async {
    if (!await _values.change(changes)) {
      throw StateError('This could not be saved on this device. Check its free space.');
    }
  }

  Future<Map<String, Object>> _matching(PreferencesFilters filter) async => {
    for (final MapEntry(:key, :value) in (await _values.read()).entries)
      if (filter.allowList?.contains(key) ?? true) key: value,
  };

  @override
  Future<void> setString(
    String key,
    String value,
    SharedPreferencesOptions options,
  ) => _change({key: value});

  @override
  Future<void> setBool(
    String key,
    bool value,
    SharedPreferencesOptions options,
  ) => _change({key: value});

  @override
  Future<void> setDouble(
    String key,
    double value,
    SharedPreferencesOptions options,
  ) => _change({key: value});

  @override
  Future<void> setInt(
    String key,
    int value,
    SharedPreferencesOptions options,
  ) => _change({key: value});

  @override
  Future<void> setStringList(
    String key,
    List<String> value,
    SharedPreferencesOptions options,
  ) => _change({
    key: [...value],
  });

  @override
  Future<String?> getString(
    String key,
    SharedPreferencesOptions options,
  ) async => (await _values.read())[key] as String?;

  @override
  Future<bool?> getBool(String key, SharedPreferencesOptions options) async =>
      (await _values.read())[key] as bool?;

  @override
  Future<double?> getDouble(
    String key,
    SharedPreferencesOptions options,
  ) async => (await _values.read())[key] as double?;

  @override
  Future<int?> getInt(String key, SharedPreferencesOptions options) async =>
      (await _values.read())[key] as int?;

  @override
  Future<List<String>?> getStringList(
    String key,
    SharedPreferencesOptions options,
  ) async =>
      ((await _values.read())[key] as List<Object?>?)?.cast<String>().toList();

  @override
  Future<void> clear(
    ClearPreferencesParameters parameters,
    SharedPreferencesOptions options,
  ) async => _change({
    for (final key in (await _matching(parameters.filter)).keys) key: null,
  });

  @override
  Future<Map<String, Object>> getPreferences(
    GetPreferencesParameters parameters,
    SharedPreferencesOptions options,
  ) => _matching(parameters.filter);

  @override
  Future<Set<String>> getKeys(
    GetPreferencesParameters parameters,
    SharedPreferencesOptions options,
  ) async => (await _matching(parameters.filter)).keys.toSet();
}

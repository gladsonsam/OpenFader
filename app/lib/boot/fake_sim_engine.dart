// Offline sim fallback answering the same Cmd and Event JSON as the real engine.
library;

import 'dart:collection';
import 'dart:convert';
import 'dart:math' as math;
import 'dart:typed_data';

import '../engine.dart';
import '../core/channel_views.dart' show canonicalSimDspRange;

import '../core/processor_presets.dart';
import '../core/channel_clipboard.dart';

part 'fake_sim_input_processors.dart';

class FakeSimEngine implements EngineApi {
  static const _stripCount = 20;
  // Small fallback fixture. Separate masters have no synthetic strip IDs.
  static const _buses = 6;
  static const _effects = 4;
  static const _assignableStrips = 14;
  static const _tapNames = [
    'Input',
    'Pre EQ',
    'Post EQ',
    'Pre fader',
    'Post fader',
    'Group',
  ];
  static const _filterNames = [
    'Low cut',
    'Low shelf',
    'Bell',
    'Vintage bell',
    'High shelf',
    'High cut',
  ];
  static List<String>? _choices(String id) {
    if (id.endsWith('_tap')) return _tapNames;
    if (id.endsWith('_type')) return _filterNames;
    return null;
  }

  static Map<String, Object> _sendDestination(String id) {
    final slot = int.parse(id.substring(4, id.indexOf('_')));
    final bus = slot <= _buses;
    final index = bus ? slot : slot - _buses;
    return {
      'key': '${bus ? "bus" : "fx"}/${index.toString().padLeft(2, "0")}',
      'label': '${bus ? "Bus" : "FX"} $index',
      'allow_self': true,
      'stereo': false,
    };
  }

  static String _family(int ch) => ch < 8
      ? 'ch'
      : ch < 10
      ? 'ret'
      : ch < 14
      ? 'fxret'
      : 'dca';
  static String _kind(int ch) => ch < 8
      ? 'in'
      : ch < 10
      ? 'ret'
      : ch < 14
      ? 'fxret'
      : 'dca';
  static int _number(int ch) => ch < 8
      ? ch + 1
      : ch < 10
      ? ch - 7
      : ch < 14
      ? ch - 9
      : ch - 13;
  static String _key(int ch) =>
      '${_family(ch)}/${_number(ch).toString().padLeft(2, '0')}';
  static String _name(int ch) =>
      '${ch < 8
          ? 'CH'
          : ch < 10
          ? 'Return'
          : ch < 14
          ? 'FX Return'
          : 'VCA'} ${_number(ch)}';
  FakeSimEngine() {
    for (var ch = 8; ch < _stripCount; ch++) {
      _params[ch].removeWhere((id, _) {
        if (ch >= 14) {
          return !{'name', 'fader', 'mute', 'color', 'icon'}.contains(id) &&
              !id.startsWith('view');
        }
        if (id == 'gain' ||
            id == 'phantom' ||
            id.startsWith('gate_') ||
            id.startsWith('hpf_')) {
          return true;
        }
        if (ch >= 10 &&
            (id == 'trim' ||
                id == 'polarity' ||
                id == 'source' ||
                id == 'usbreturn' ||
                id == 'link' ||
                id.startsWith('comp_'))) {
          return true;
        }
        final slot = int.tryParse(
          RegExp(r'^send(\d+)_').firstMatch(id)?[1] ?? '',
        );
        return ch >= 10 && slot != null && slot > _buses;
      });
    }
  }
  int _processorRevision = 0;
  int _processorEpoch = 0;
  final List<Strip> _strips = List.generate(
    _stripCount,
    (i) =>
        Strip(ch: i, key: _key(i), name: _name(i), fader: 0.75, muted: false),
  );
  // Every advertised leaf carries an engineering-unit value and survives resync.
  static const _defaults = <String, Object>{
    'fader': 0.75,
    'mute': false,
    'gain': 0.0,
    'trim': 0.0,
    'phantom': false,
    'polarity': false,
    'pan': 0.0,
    'lr_assign': true,
    'link': false,
    'usbreturn': 0,
    'hpf_on': false,
    'hpf_freq': 80.0,
    'eq_on': false,
    'gate_on': false,
    'gate_thr': -50.0,
    'gate_range': 60.0,
    'gate_att': 1.0,
    'gate_hold': 50.0,
    'gate_rel': 100.0,
    'comp_on': false,
    'comp_thr': -20.0,
    'comp_ratio': 2.0,
    'comp_knee': 3.0,
    'comp_makeup': 0.0,
    'comp_att': 10.0,
    'comp_hold': 20.0,
    'comp_rel': 100.0,
  };
  final List<Map<String, Object>> _params = List.generate(
    _stripCount,
    (ch) => {
      ..._defaults,
      'name': _name(ch),
      for (var g = 1; g <= 6; g++) 'dca${g}_assign': false,
      for (var g = 1; g <= 6; g++) 'view${g}_assign': false,
      'source': 'Local ${ch + 1}',
      for (var band = 1; band <= 4; band++) ...{
        'eq${band}_freq': [100.0, 2000.0, 5000.0, 10000.0][band - 1],
        'eq${band}_gain': 0.0,
        'eq${band}_q': 1.0,
        'eq${band}_type': [1, 2, 2, 4][band - 1],
      },
      for (var slot = 1; slot <= _buses + _effects; slot++) ...{
        'send${slot}_level': -90.0,
        'send${slot}_pan': 0.0,
        'send${slot}_tap': 4,
        'send${slot}_on': true,
      },
    },
  );
  final _busFaders = List.filled(_buses, 0.75);
  final _busMuted = List.filled(_buses, false);
  final _muteGroups = List.filled(6, false);
  final _subMembers = <(int, int)>{};
  final _muteMembers = <(int, int)>{};
  double _mainFader = 0.8;
  bool _mainMuted = false;
  final List<bool> _solos = List.filled(_stripCount, false);

  // Subgroup masters mirror the native sim initial values.
  final List<double> _subgroupFaders = List.filled(6, 0);
  final List<bool> _subgroupMuted = List.filled(6, false);
  final Queue<String> _mailbox = Queue<String>();
  void _emit(Map<String, Object?> frame) => _mailbox.add(jsonEncode(frame));
  final Map<int, String> _pendingSpectra = {};
  final Stopwatch _signalClock = Stopwatch()..start();
  int _lastMeterTick = -1;
  int _binSeq = 0;

  @override
  Future<String> boot() async {
    _processorEpoch++;
    _emit({'type': 'you', 'id': 'client-1'});
    _emit({'type': 'sync_epoch', 'epoch': _processorEpoch});
    _snapshot();
    return 'client-1';
  }

  void _snapshot() {
    _emit({
      'type': 'caps',
      'console_controls': false,
      'input_processor_guard': true,
      'channel_processing_guard': true,
      'driver': 'sim',
      'topology': [
        for (final first in [0, 8, 10, 14])
          {
            'key': _family(first),
            'kind': _kind(first),
            'params_scope': [_kind(first)],
            'label': first == 0
                ? 'Inputs'
                : first == 8
                ? 'Returns'
                : first == 10
                ? 'FX returns'
                : 'VCA 1-6',
            'name_prefix': first == 0
                ? 'CH'
                : first == 8
                ? 'Return'
                : first == 10
                ? 'FX Return'
                : 'VCA',
            'first': first,
            'count': first == 0
                ? 8
                : first == 8
                ? 2
                : first == 10
                ? 4
                : 6,
          },
      ],
      'stereo_pairs': [
        for (var i = 0; i < 10; i += 2) [i, i + 1],
      ],
      'groups': {
        'subgroups': _subgroupFaders.length,
        'buses': _busFaders.length,
        'mute_groups': _muteGroups.length,
      },
      'params': [
        for (final id in _params.first.keys)
          {
            'id': id,
            if (id == 'name')
              'presentations': [
                {
                  'text': {
                    'max_utf8_bytes': 16,
                    'allow_empty': false,
                    'allow_edge_whitespace': true,
                  },
                },
              ],
            'scope': 'channel',
            'scopes': [
              for (final first in [0, 8, 10, 14])
                if (_params[first].containsKey(id)) _kind(first),
            ],
            'kind': _params.first[id] is bool
                ? 'bool'
                : _params.first[id] is String
                ? 'text'
                : id.endsWith('_type') ||
                      id.endsWith('_tap') ||
                      id == 'usbreturn'
                ? 'enum'
                : 'float',
            if (_choices(id) case final labels?) ...{
              'min': 0,
              'max': labels.length - 1,
              'unit': '',
              'presentations': [
                {
                  'choices': [
                    for (final (index, label) in labels.indexed)
                      {'value': index, 'label': label},
                  ],
                },
              ],
            },
            if (RegExp(r'^send\d+_level$').hasMatch(id)) ...{
              'min': -90,
              'max': 10,
              'unit': 'dB',
              'presentations': [
                {'destination': _sendDestination(id)},
              ],
            },
            if (id == 'pan' || RegExp(r'^send\d+_pan$').hasMatch(id)) ...{
              'min': -100,
              'max': 100,
              'unit': '%',
            },
            if (canonicalSimDspRange(id) case final range?) ...{
              'min': range.first,
              'max': range.last,
              'kind': 'float',
              'unit': id.endsWith('_freq')
                  ? 'Hz'
                  : RegExp(r'_(att|hold|rel)$').hasMatch(id)
                  ? 'ms'
                  : id == 'gain' ||
                        id == 'trim' ||
                        RegExp(r'_(thr|range|makeup|gain)$').hasMatch(id)
                  ? 'dB'
                  : '',
            },
          },
      ],
    });
    _echoMain();
    for (var bus = 0; bus < _busFaders.length; bus++) {
      _echoBus(bus);
    }
    for (var group = 0; group < _muteGroups.length; group++) {
      _echoMuteGroup(group);
    }
    for (var ch = 0; ch < _assignableStrips; ch++) {
      for (var group = 0; group < _subgroupFaders.length; group++) {
        _echoMembership(ch, group, false);
      }
      for (var group = 0; group < _muteGroups.length; group++) {
        _echoMembership(ch, group, true);
      }
    }
    for (var group = 0; group < _subgroupFaders.length; group++) {
      _echoSubgroup(group);
    }
    for (var ch = 0; ch < _params.length; ch++) {
      _echoSolo(ch);
      _emit({
        'type': 'params',
        'ch': ch,
        'values': _params[ch],
        'authority': {for (final field in _params[ch].keys) field: 'verified'},
      });
    }
    _emit({
      'type': 'state',
      'driver': 'sim',
      'strips': [
        for (final s in _strips)
          {
            'ch': s.ch,
            'key': s.key,
            'name': s.name,
            'fader': s.fader,
            'muted': s.muted,
          },
      ],
    });
  }

  @override
  Future<void> cmd(String clientId, String json) async {
    final c = jsonDecode(json) as Map<String, dynamic>;
    if (Cmds.isLiveEdit(c['cmd']) &&
        c.containsKey('epoch') &&
        c['epoch'] != _processorEpoch) {
      _mailbox.add(jsonEncode({
        'type': 'error',
        'message': 'Mixer changed. Reopen the control.',
      }));
      return;
    }
    final ch = (c['ch'] as num?)?.toInt();
    if (ch != null &&
        (ch < 0 || ch >= _strips.length) &&
        c['cmd'] != 'input_processor') {
      return;
    }
    switch (c['cmd']) {
      case 'console_controls':
        _emit({
          'type': 'console_controls',
          'driver': 'sim',
          'epoch': _processorEpoch,
          'request_id': c['request_id'],
          'node': {
            'path': c['path'],
            'label': 'Console controls',
            'items': [],
            'unavailable_reason':
                'The offline simulator has no native console controls.',
          },
        });
        return;
      case 'console_control_set':
        _emit({
          'type': 'console_control_result',
          'driver': 'sim',
          'epoch': _processorEpoch,
          'request_id': c['request_id'],
          'status': 'rejected',
          'message': 'The offline simulator has no native console controls.',
        });
        return;
      case 'hello':
        _publishPolicy();
        _mailbox.add(jsonEncode({
          'type': 'hello',
          'binary_meters': c['binary_meters'] == true,
          'taps': c['taps'] == true,
          'version': 'offline',
          if (c['strip_params'] == true) 'strip_params': true,
        }));
        return;
      case 'processor_group':
        _mailbox.add(jsonEncode({
          'type': 'processor_group_result',
          for (final key in ['request_id', 'driver', 'epoch', 'operation'])
            key: c[key],
          'result': {
            'status': 'unsupported',
            'message': 'No grouped input settings available',
          },
        }));
        return;
      case 'layer_action':
        _mailbox.add(jsonEncode({
          'type': 'layer_action_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'operation': c['operation'],
          'result': {
            'status': 'unsupported',
            'message': 'Layer actions unavailable on this mixer.',
          },
        }));
        return;
      case 'gain_compensation':
        _mailbox.add(jsonEncode({
          'type': 'gain_compensation_result',
          for (final key in const [
            'request_id', 'driver', 'epoch', 'key', 'operation',
          ])
            key: c[key],
          'result': {
            'status': 'unavailable',
            'targets': [],
            'message': 'Gain compensation unavailable',
          },
        }));
        return;
      case 'feedback_eq':
        _mailbox.add(jsonEncode({
          'type': 'feedback_eq_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'operation': c['operation'],
          'result': {
            'status': 'rejected',
            'message': 'Feedback EQ requires a live analyzer.',
          },
        }));
        return;
      case 'send_tap_batch':
        _mailbox.add(jsonEncode({
          'type': 'send_tap_batch_result',
          for (final key in const ['request_id', 'driver', 'epoch', 'operation'])
            key: c[key],
          'result': {'status': 'unsupported'},
        }));
        return;
      case 'monitor_group':
        _mailbox.add(jsonEncode({
          'type': 'monitor_group_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'operation': c['operation'],
          'result': {
            'status': 'unsupported',
            'message': 'Monitor groups require a supported mixer.',
          },
        }));
        return;
      case 'input_link':
        _mailbox.add(jsonEncode({
          'type': 'input_link_result',
          for (final key in const [
            'request_id', 'driver', 'epoch', 'key', 'linked', 'operation',
          ])
            key: c[key],
          'members': [],
          'changes': [],
          'status': 'refused',
          'message': 'Pair review unavailable.',
        }));
        return;
      case 'setup_action':
        _mailbox.add(jsonEncode({
          'type': 'setup_action_result',
          for (final key in const [
            'request_id', 'driver', 'epoch', 'action', 'operation',
          ])
            key: c[key],
          'status': 'refused',
          'message': 'Setup action unavailable.',
        }));
        return;
      case 'route_step':
        _mailbox.add(jsonEncode({
          'type': 'route_step_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'destination': c['destination'],
          'status': 'refused',
          'message': 'Route mapping requires a supported mixer.',
        }));
        return;
      case 'mix_copy':
        _mailbox.add(jsonEncode({
          'type': 'mix_copy_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'operation': c['operation'],
          'result': {
            'status': 'unsupported',
            'message': 'Mix copy requires a supported mixer.',
          },
        }));
        return;
      case 'diagnostics':
        _emit({
          'type': 'diagnostics',
          'driver': 'sim',
          'epoch': _processorEpoch,
          'data': {
            'supported': false,
            'offset': 0,
            'total': 0,
            'rows': [],
            'reason': 'The offline fallback has no received hardware data.',
          },
        });
        return;
      case 'scene_file':
        _mailbox.add(jsonEncode({
          'type': 'scene_file_result',
          'request_id': c['request_id'],
          'result': {
            'ok': false,
            'message': 'Scene files require the local Rust engine.',
          },
        }));
        return;
      case 'prepare':
        _mailbox.add(jsonEncode({
          'type': 'prepare_result',
          'request_id': c['request_id'],
          'result': {
            'ok': false,
            'message': 'Shows for a mixer require the local Rust engine.',
          },
        }));
        return;
      case 'mixer_name':
        _mailbox.add(jsonEncode({
          'type': 'mixer_name_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'operation': (c['action'] as Map?)?['op'],
          'result': {'status': 'unsupported'},
        }));
        return;
      case 'lan_read':
      case 'lan_write':
        _mailbox.add(jsonEncode({
          'type': 'lan_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'operation': c['cmd'] == 'lan_write' ? 'write' : 'read',
          'result': {'status': 'unsupported'},
        }));
        return;
      case 'native_library':
        _emit({
          'type': 'native_library_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'operation': (c['action'] as Map?)?['op'],
          'result': {
            'status': 'rejected',
            'message': 'Provider libraries unavailable in the fallback engine. Use the Rust simulator.',
            'inventory': null,
          },
        });
        return;
      case 'fx_preset_cancel':
      case 'native_library_cancel':
        return;
      case 'local_library_status':
        _emit({
          'type': 'local_library_status',
          'mode': 'memory',
          'status': 'error',
          'revision': 0,
          'guarded_recall': false,
          'error':
              'Local scenes/shows are unsupported in the offline fallback. No durable library is available.',
        });
        return;
      case 'local_library_recall':
        _mailbox.add(jsonEncode({
          'type': 'local_library_recall_result',
          'request_id': c['request_id'],
          'driver': c['driver'],
          'epoch': c['epoch'],
          'scene': c['scene'],
          'revision': 0,
          'status': 'refused',
          'overrode_locks': [],
          'message': 'Local recall unavailable in the fallback engine.',
        }));
        return;
      case 'local_library_mutate':
        final action = c['action'];
        if (c['request_id'] is String &&
            action is Map &&
            LocalLibraryAction.operations.contains(action['op'])) {
          _emit({
            'type': 'local_library_result',
            'request_id': c['request_id'],
            'operation': action['op'],
            'revision': 0,
            'status': 'rejected',
            'mode': 'memory',
            'error': 'Local scenes/shows and library reset are unsupported in the offline fallback. Nothing was changed.',
          });
        }
        return;
      case 'forget_saved_mixers':
        // This fallback has no remembered-address map or durable storage.
        // Clearing its empty memory-only map performs no hardware action.
        if (c['request_id'] is String &&
            (c['request_id'] as String).isNotEmpty) {
          _emit({
            'type': 'device_operation_complete',
            'request_id': c['request_id'],
            'operation': 'forget_saved_mixers',
            'results': [],
            'error': null,
          });
        }
        return;
      case 'refresh_devices':
      case 'discover_devices':
        if (c['cmd'] == 'discover_devices') {
          _emit({
            'type': 'servers',
            'request_id': c['request_id'],
            'list': [],
            'scanned_at': 0,
            'error': 'Searching for computers is unavailable in the fallback engine.',
          });
        }
        _emit({'type': 'devices', 'list': [], 'scanned_at': 0});
        _emit({
          'type': 'device_operation_complete',
          'request_id': c['request_id'],
          'operation': c['cmd'] == 'refresh_devices' ? 'refresh' : 'discover',
          'results': [
            if (c['cmd'] == 'refresh_devices')
              for (final addr in (c['hosts'] as List? ?? const []))
                {'addr': addr, 'status': 'unsupported'},
          ],
          'error': 'Hardware discovery is unavailable in the offline fallback',
        });
        return;
      case 'destination_param':
        _emit({
          'type': 'destination_control_result',
          'request_id': c['request_id'],
          'epoch': c['epoch'],
          'accepted': false,
          'message':
              'Destination controls are unavailable in the offline fallback.',
        });
        return;
      case 'input_processor':
        _inputProcessor(c);
        return;
      case 'param':
      case 'param_guarded':
        if (ch == null) return;
        if (c['cmd'] == 'param_guarded') {
          final expected = c['expect'];
          if (expected is! Map ||
              expected.isEmpty ||
              expected.length > 8 ||
              expected.entries.any((e) => _params[ch][e.key] != e.value)) {
            _emit({
              'type': 'error',
              'ch': ch,
              'message': 'Input source changed; reopen the control.',
            });
            return;
          }
        }
        final field = c['field'];
        final value = c['value'];
        if (field is! String || !_params[ch].containsKey(field)) return;
        if (field == 'link' && value is bool) {
          _processorRevision++;
          final left = ch - ch % 2;
          final right = left + 1;
          if (right >= _params.length) return;
          final peer = ch == left ? right : left;
          if (value && _params[left]['link'] != true) {
            for (final entry in Map<String, Object>.from(_params[ch]).entries) {
              if (const {
                'source',
                'source_a',
                'source_b',
                'source_select',
                'trim',
                'gain',
                'phantom',
                'usbreturn',
                'link',
                'pan',
              }.contains(entry.key)) {
                continue;
              }
              _params[peer][entry.key] = entry.value;
            }
            _strips[peer].name = _params[peer]['name'] as String;
            _strips[peer].fader = (_params[peer]['fader'] as num).toDouble();
            _strips[peer].muted = _params[peer]['mute'] as bool;
            _params[left]['pan'] = 0.0;
          }
          for (final member in [left, right]) {
            _params[member]['link'] = value;
            _emit({
              'type': 'params',
              'ch': member,
              'values': _params[member],
              'authority': {
                for (final id in _params[member].keys) id: 'verified',
              },
            });
          }
          return;
        }
        if (field == 'name' &&
            (value is! String ||
                value.isEmpty ||
                utf8.encode(value).length > 16)) {
          _emit({
            'type': 'error',
            'ch': ch,
            'message':
                'This channel name is empty or too long. Try a shorter name.',
          });
          return;
        }
        final current = _params[ch][field];
        if (value is num && !_validNumber(field, value)) {
          _mailbox.add(
            jsonEncode({
              'type': 'error',
              'ch': ch,
              'message': 'Value is outside the simulation range.',
            }),
          );
          return;
        }
        if ((current is num && value is num && value.isFinite) ||
            (current is bool && value is bool) ||
            (current is String && value is String)) {
          if (current != value) _processorRevision++;
          _params[ch][field] = value as Object;
          if (field == 'fader' && value is num) {
            _strips[ch].fader = value.toDouble();
          }
          if (field == 'name' && value is String) _strips[ch].name = value;
          if (field == 'mute' && value is bool) _strips[ch].muted = value;
          _emit({
            'type': 'param',
            'ch': ch,
            'field': field,
            'value': value,
            'authority': 'verified',
          });
        }
        return;
      case 'scan':
        _emit({'type': 'devices', 'list': [], 'scanned_at': 0});
        return;
      case 'probe':
      case 'connect_device':
        _emit({
          'type': 'error',
          'message':
              'Hardware connections are unavailable in the offline fallback',
        });
        return;
      case 'connect':
        if (c['driver'] != null && c['driver'] != 'sim') {
          _emit({
            'type': 'error',
            'message':
                'Hardware connections are unavailable in the offline fallback',
          });
          return;
        }
        _processorEpoch++;
        _emit({'type': 'sync_epoch', 'epoch': _processorEpoch});
        _snapshot();
        return;
      case 'bus_fader':
      case 'bus_mute':
        final bus = c['bus'];
        if (bus is! int || bus < 0 || bus >= _busFaders.length) return;
        if (c['cmd'] == 'bus_fader') {
          final level = c['value'];
          if (level is! num || !level.isFinite || level < 0 || level > 1) {
            return;
          }
          _busFaders[bus] = level.toDouble();
        } else {
          final muted = c['muted'];
          if (muted is! bool) return;
          _busMuted[bus] = muted;
        }
        _echoBus(bus);
        return;
      case 'mute_group':
        final group = c['group'];
        final muted = c['muted'];
        if (group is! int ||
            group < 0 ||
            group >= _muteGroups.length ||
            muted is! bool) {
          return;
        }
        _muteGroups[group] = muted;
        _echoMuteGroup(group);
        return;
      case 'subgroup_assign':
      case 'mute_group_assign':
        final group = c['group'];
        final member = c['member'];
        final mute = c['cmd'] == 'mute_group_assign';
        final count = mute ? _muteGroups.length : _subgroupFaders.length;
        if (ch == null ||
            ch >= _assignableStrips ||
            group is! int ||
            group < 0 ||
            group >= count ||
            member is! bool) {
          return;
        }
        final members = mute ? _muteMembers : _subMembers;
        if (member) {
          members.add((ch, group));
        } else {
          members.remove((ch, group));
        }
        _echoMembership(ch, group, mute);
        return;
      case 'main_fader':
        final value = c['value'];
        if (value is! num || !value.isFinite || value < 0 || value > 1) {
          return;
        }
        _mainFader = value.toDouble();
        _echoMain();
        return;
      case 'main_mute':
        final muted = c['muted'];
        if (muted is! bool) return;
        _mainMuted = muted;
        _echoMain();
        return;
      case 'solo':
        final soloed = c['soloed'];
        if (ch == null || soloed is! bool) return;
        _solos[ch] = soloed;
        _echoSolo(ch);
        return;
      case 'clear_solo':
        for (var ch = 0; ch < _solos.length; ch++) {
          if (!_solos[ch]) continue;
          _solos[ch] = false;
          _echoSolo(ch);
        }
        return;
      case 'subgroup_fader':
      case 'subgroup_mute':
        final group = c['group'];
        if (group is! int || group < 0 || group >= _subgroupFaders.length) {
          return;
        }
        if (c['cmd'] == 'subgroup_fader') {
          final value = c['value'];
          if (value is! num || !value.isFinite || value < 0 || value > 1) {
            return;
          }
          _subgroupFaders[group] = value.toDouble();
        } else {
          final muted = c['muted'];
          if (muted is! bool) return;
          _subgroupMuted[group] = muted;
        }
        _echoSubgroup(group);
        return;
      case 'fader':
        final value = c['value'];
        if (ch == null || value is! num || !_validNumber('fader', value)) {
          return;
        }
        _strips[ch].fader = value.toDouble();
        _params[ch]['fader'] = _strips[ch].fader;
        _echo(ch, 'fader', _strips[ch].fader);
        return;
      case 'mute':
        final muted = c['muted'];
        if (ch == null || muted is! bool) return;
        _strips[ch].muted = muted;
        _params[ch]['mute'] = _strips[ch].muted;
        _echo(ch, 'mute', _strips[ch].muted);
        return;
    }
  }

  bool _validNumber(String field, num value) {
    if (!value.isFinite) return false;
    final choices = _choices(field);
    if (choices != null) {
      return value == value.roundToDouble() &&
          value >= 0 &&
          value < choices.length;
    }
    if (field == 'fader') return value >= 0 && value <= 1;
    if (field == 'pan' || field.endsWith('_pan')) return value.abs() <= 100;
    if (field.endsWith('_level')) return value >= -90 && value <= 10;
    if (field == 'usbreturn') {
      return value == value.roundToDouble() && value >= 0 && value <= 17;
    }
    final range = canonicalSimDspRange(field);
    return range != null && value >= range.first && value <= range.last;
  }

  void _echoBus(int bus) {
    _mailbox.add(
      jsonEncode({
        'type': 'bus',
        'bus': bus,
        'fader': _busFaders[bus],
        'muted': _busMuted[bus],
        'key': 'bus/${(bus + 1).toString().padLeft(2, '0')}',
      }),
    );
  }

  void _echoMuteGroup(int group) {
    _mailbox.add(
      jsonEncode({
        'type': 'mute_group',
        'group': group,
        'muted': _muteGroups[group],
      }),
    );
  }

  void _echoMembership(int ch, int group, bool mute) {
    _mailbox.add(
      jsonEncode({
        'type': mute ? 'mute_group_assign' : 'subgroup_assign',
        'ch': ch,
        'group': group,
        'member': (mute ? _muteMembers : _subMembers).contains((ch, group)),
      }),
    );
  }

  void _echoMain() {
    _emit({'type': 'main', 'fader': _mainFader, 'muted': _mainMuted});
  }

  void _echoSolo(int ch) {
    _emit({
      'type': 'solo',
      'ch': ch,
      'key': _strips[ch].key,
      'soloed': _solos[ch],
    });
  }

  void _echoSubgroup(int group) {
    _emit({
      'type': 'subgroup',
      'group': group,
      'fader': _subgroupFaders[group],
      'muted': _subgroupMuted[group],
      'key': 'subgroup/${(group + 1).toString().padLeft(2, '0')}',
    });
  }

  // The verified delta updates the strip without re-sending the full
  // catalogue and all assignments on every drag.
  void _echo(int ch, String field, Object value) {
    _emit({
      'type': 'param',
      'ch': ch,
      'field': field,
      'value': value,
      'authority': 'verified',
    });
  }

  // Latest-only 20 Hz source sampled by the existing shell poll loop.
  // Both encodings drain this same source so extra polls never replay it.
  List<double>? _takeMeterLevels() {
    final tick = _signalClock.elapsedMilliseconds ~/ 50;
    if (tick == _lastMeterTick) return null;
    _lastMeterTick = tick;
    final t = tick * 0.025;
    for (var ch = 0; ch < _strips.length; ch++) {
      // Pre-mute signal preview, like the desk's own level stream: mute
      // never hides the input here, the mute button shows the state.
      final level = _inputLevel(ch, t) * _strips[ch].fader;
      _pendingSpectra[ch] = jsonEncode({
        'type': 'spectrum',
        'ch': ch,
        'bins': _demoSpectrum(ch, level),
      });
    }
    return [
      for (var i = 0; i < _strips.length; i++)
        _inputLevel(i, t) * _strips[i].fader,
    ];
  }

  double _inputLevel(int i, double t) {
    if (_kind(i) == 'dca') return 0;
    final phase = i * 0.7;
    final rate = 0.65 + (i % 5) * 0.07;
    final phrase =
        (0.5 +
                0.35 * math.sin(t * rate + phase) +
                0.15 * math.sin(t * 1.7 + phase * 1.3))
            .clamp(0.0, 1.0);
    return math.pow(10.0, (-36.0 + 24.0 * phrase) / 20.0).toDouble();
  }

  // Kept in sync with SimDriver.demo_spectrum.
  List<double> _demoSpectrum(int ch, double level) {
    if (level <= 0) return List.filled(64, 0);
    final envelope = ((20 * math.log(level) / math.ln10 + 90) / 70).clamp(
      0.0,
      1.0,
    );
    return List.generate(64, (bin) {
      final x = bin.toDouble();
      double peak(double center, double width) =>
          math.exp(-.5 * math.pow((x - center) / width, 2));
      final profile =
          .012 +
          .92 * peak(12 + (ch % 3).toDouble(), 3) +
          .55 * peak(23 + (ch % 4).toDouble(), 3.8) +
          .20 * peak(34, 5);
      final texture = .85 + .15 * math.cos(x * 1.9 + ch * .7);
      return (profile * texture * envelope).clamp(0.0, 1.0);
    });
  }

  int _drainCap(int cap) => cap == 0 ? 512 : cap.clamp(1, 4096);

  @override
  Future<List<String>> poll(String clientId, int cap) async {
    final limit = _drainCap(cap);
    final out = <String>[];
    // Keep undelivered controls queued when a caller requests a small cap.
    while (_mailbox.isNotEmpty && out.length < limit) {
      out.add(_mailbox.removeFirst());
    }
    if (out.length < limit) {
      final levels = _takeMeterLevels();
      if (levels != null) {
        out.add(jsonEncode({'type': 'meters', 'levels': levels}));
      }
    }
    while (_pendingSpectra.isNotEmpty && out.length < limit) {
      out.add(_pendingSpectra.remove(_pendingSpectra.keys.first)!);
    }
    return out;
  }

  @override
  Future<Uint8List> pollBinary(String clientId, int cap) async {
    // Same synthetic meter frame as poll, in the compact binary layout.
    final levels = _takeMeterLevels();
    if (levels == null) return Uint8List(0);
    final n = levels.length;
    final frame = ByteData(binHeaderLen + n * 2);
    frame.setUint8(0, binTypeMeters);
    frame.setUint8(1, binVersion);
    frame.setUint16(2, n, Endian.little);
    frame.setUint32(4, _binSeq, Endian.little);
    _binSeq = (_binSeq + 1) & 0xffffffff;
    frame.setUint32(8, (_lastMeterTick * 50) & 0xffffffff, Endian.little);
    for (var i = 0; i < n; i++) {
      frame.setUint16(
        binHeaderLen + i * 2,
        (levels[i].clamp(0.0, 1.0) * 65535).round(),
        Endian.little,
      );
    }
    final frameBytes = frame.buffer.asUint8List();
    final out = Uint8List(4 + frameBytes.length);
    ByteData.sublistView(out).setUint32(0, frameBytes.length, Endian.little);
    out.setRange(4, out.length, frameBytes);
    return out;
  }

  void _publishPolicy() {
    _mailbox.add(jsonEncode({
      'type': 'client_policy',
      'id': 'client-1',
      'role': 'admin',
      'allowed_strips': null,
      'allow_main': true,
      'allow_main_faders': true,
      'allow_rename': true,
      'allow_recall': true,
      'allow_files': true,
      'max_fader': 1.0,
    }));
  }

  @override
  Future<void> resync(String clientId) async {
    _snapshot();
    _publishPolicy();
  }
}

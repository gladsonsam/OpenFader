import '../osc.dart';
import 'client.dart';

extension XairMeters on XairProbe {
  Future<void> metersPass() async {
    await check('Meters coverage', () async {
      throw Blocked('No meters checks written yet');
    });
  }
}

import '../osc.dart';
import 'client.dart';

extension XairRouting on XairProbe {
  Future<void> routingPass() async {
    await check('Routing coverage', () async {
      throw Blocked('No routing checks written yet');
    });
  }
}

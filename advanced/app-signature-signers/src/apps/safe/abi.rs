//! Safe ABI bindings: the Safe itself, its factories and libraries, and the modules
//! Safe{Wallet} uses. Sources: https://github.com/safe-global/safe-smart-account (v1.3.0, v1.4.1,
//! v1.5.0), https://github.com/safe-global/safe-modules (4337, allowances).

#![allow(missing_docs)]

use alloy::sol;

sol! {
    interface ISafe {
        function execTransaction(address to, uint256 value, bytes data, uint8 operation, uint256 safeTxGas, uint256 baseGas, uint256 gasPrice, address gasToken, address refundReceiver, bytes signatures) external payable returns (bool success);
        function setup(address[] _owners, uint256 _threshold, address to, bytes data, address fallbackHandler, address paymentToken, uint256 payment, address paymentReceiver) external;
        function addOwnerWithThreshold(address owner, uint256 _threshold) external;
        function removeOwner(address prevOwner, address owner, uint256 _threshold) external;
        function swapOwner(address prevOwner, address oldOwner, address newOwner) external;
        function changeThreshold(uint256 _threshold) external;
        function enableModule(address module) external;
        function disableModule(address prevModule, address module) external;
        function setGuard(address guard) external;
        /// v1.5.0.
        function setModuleGuard(address moduleGuard) external;
        function setFallbackHandler(address handler) external;
        /// v1.1.1 and earlier.
        function changeMasterCopy(address _masterCopy) external;
        function approveHash(bytes32 hashToApprove) external;
    }

    interface ISafeProxyFactory {
        function createProxyWithNonce(address _singleton, bytes initializer, uint256 saltNonce) external returns (address proxy);
        /// v1.4.1+.
        function createChainSpecificProxyWithNonce(address _singleton, bytes initializer, uint256 saltNonce) external returns (address proxy);
        function createProxyWithCallback(address _singleton, bytes initializer, uint256 saltNonce, address callback) external returns (address proxy);
    }

    interface IMultiSend {
        function multiSend(bytes transactions) external payable;
    }

    interface ISignMessageLib {
        function signMessage(bytes _data) external;
    }

    interface ISafeMigration {
        function migrateSingleton() external;
        function migrateWithFallbackHandler() external;
        function migrateL2Singleton() external;
        function migrateL2WithFallbackHandler() external;
    }

    interface ISafeToL2Migration {
        function migrateToL2(address l2Singleton) external;
        function migrateFromV111(address l2Singleton, address fallbackHandler) external;
    }

    interface ISafeToL2Setup {
        function setupToL2(address l2Singleton) external;
    }

    /// SafeModuleSetup (v0.3.0) and AddModulesLib (v0.2.0) share this function.
    interface ISafeModuleSetup {
        function enableModules(address[] modules) external;
    }

    interface ISafe4337Module {
        function executeUserOp(address to, uint256 value, bytes data, uint8 operation) external;
        function executeUserOpWithErrorString(address to, uint256 value, bytes data, uint8 operation) external;
    }

    interface IAllowanceModule {
        function addDelegate(address delegate) external;
        function removeDelegate(address delegate, bool removeAllowances) external;
        function setAllowance(address delegate, address token, uint96 allowanceAmount, uint16 resetTimeMin, uint32 resetBaseMin) external;
        function resetAllowance(address delegate, address token) external;
        function deleteAllowance(address delegate, address token) external;
        function executeAllowanceTransfer(address safe, address token, address to, uint96 amount, address paymentToken, uint96 payment, address delegate, bytes signature) external;
    }
}

# SPDX-License-Identifier: GPL-2.0-only
"""Compare the signed SDK system's public key with its pinned chain descriptor."""
from pathlib import Path

from avbtool import Avb, AvbChainPartitionDescriptor, AvbVBMetaHeader, ImageHandler

# The caller first authenticates the SDK archive and the Android avbtool module.
# avbtool verify_image is then run separately for the two different signers.
avb = Avb()
sdk = ImageHandler("base.img", read_only=True)
_, _, descriptors, _ = avb._parse_image(sdk)
chain, = (d for d in descriptors if isinstance(d, AvbChainPartitionDescriptor))
if chain.partition_name != "system" or chain.rollback_index_location != 1:
    raise ValueError("Unexpected SDK chain")

system = ImageHandler("system.img", read_only=True)
footer, header, _, _ = avb._parse_image(system)
system.seek(footer.vbmeta_offset + AvbVBMetaHeader.SIZE
            + header.authentication_data_block_size + header.public_key_offset)
if chain.public_key != system.read(header.public_key_size):
    raise ValueError("Unexpected SDK system signing key")
Path("system.avbpubkey").write_bytes(chain.public_key)
